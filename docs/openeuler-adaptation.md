# SimCore 面向 openEuler 24.03 LTS 开源操作系统深度适配与部署指南

> **适配目标平台**：openEuler 22.03 LTS SP3/SP4、**openEuler 24.03 LTS**（支持 `x86_64`、鲲鹏 `aarch64`、`riscv64` 全架构）  
> **开发高校与团队**：复旦大学 `SimCore` 团队（`T2026102469913154`）  
> **打包与脚本路径**：[`packaging/openeuler/`](../packaging/openeuler)

---

## 目录

1. [openEuler 适配定位与原生架构优势](#1-openeuler-适配定位与原生架构优势)
2. [零外部依赖离线构建机制（EulerMaker / OBS 沙箱兼容）](#2-零外部依赖离线构建机制eulermaker--obs-沙箱兼容)
3. [无头 SSH 多窗格终端调试座舱 (`simcore tui`)](#3-无头-ssh-多窗格终端调试座舱-simcore-tui)
4. [标准 openEuler RPM 打包规范详解 (`simcore.spec`)](#4-标准-openeuler-rpm-打包规范详解-simcorespec)
5. [openEuler 24.03 LTS 多阶段安全容器交付 (`Dockerfile.openeuler`)](#5-openeuler-2403-lts-多阶段安全容器交付-dockerfileopeneuler)
6. [一键自动化构建与部署工具链 (`install_openeuler.sh`)](#6-一键自动化构建与部署工具链-install_openeulersh)
7. [宿主机 Linux `perf` 与客户机火焰图/Roofline 双层协同剖析](#7-宿主机-linux-perf-与客户机火焰图roofline-双层协同剖析)
8. [高校 openEuler 云原生系统实验室规模化部署方案](#8-高校-openeuler-云原生系统实验室规模化部署方案)

---

## 1. openEuler 适配定位与原生架构优势

《2026 全国大学生计算机系统能力大赛操作系统设计赛华东区域赛技术方案》鼓励参赛团队基于 **openEuler** 等国产开源操作系统开发高质量系统模拟器与调试剖析工具。在真实的 openEuler 服务器、鲲鹏算力节点与高校信创实验机房中，传统系统模拟器往往面临三大落地阻碍：

1. **复杂的桌面图形库与第三方依赖冲突**：诸如 Ripes 强依赖高版本 Qt6 图形栈，无法在最小化安装的 openEuler Server 纯 SSH 节点上直接运行；QEMU 与 gem5 依赖数十个 C/Python 库，编译耗时长、依赖冲突频发；
2. **断网构建环境下的供应链壁垒**：常规 Rust 工程依赖上百个 `crates.io` 第三方包，在企业内网、高校隔离考场或 openEuler 官方 **EulerMaker / Open Build Service (OBS)** 禁网构建沙箱中难以直接通过源码审计；
3. **跨宿主指令集可移植性问题**：部分模拟器内嵌平台相关的 C/汇编 JIT 代码或未对齐裸指针转换，从 `x86_64` 迁移至 **鲲鹏 `aarch64`** 或 **openEuler `riscv64`** 时易出现字节序与内存对齐崩溃。

**SimCore 的 openEuler 原生设计对策**：
- **100% 纯标准库 Safe Rust（`#![forbid(unsafe_code)]`）**：仅依赖 openEuler 官方源原生自带的 `rust` 与 `cargo` 软件包，无需连接任何外部包源即可 `--offline` 秒级编译；
- **三大主流架构字节级一致**：全部整数、ELF64、VirtIO 与大端序 FDT 设备树序列化均使用显式 `from_le_bytes` / `to_be_bytes` 编写，在 openEuler `x86_64`、鲲鹏 `aarch64` 与 `riscv64` 上产出 100% 确定性一致的模拟结果，且耦合式 `SoftTLB + 宏操作融合超循环` 实现 **`324.86–368.58 MIPS`** 的极速吞吐；
- **双态零依赖交互界面（`SimCore Studio` Web + `simcore tui` 纯 SSH 终端座舱）**：既可通过 HTTP 端口提供零外部 CDN 浏览器全栈工作台，也可在不开放任何附加端口的纯 SSH 会话中直接运行 **`simcore tui`** 终端多窗格调试器！

---

## 2. 零外部依赖离线构建机制（EulerMaker / OBS 沙箱兼容）

在 openEuler 22.03 LTS 或 **openEuler 24.03 LTS** 环境中，从裸系统安装编译器到完成全工作空间 9 大 Crate 编译与十阶实验锁步验证仅需以下标准步骤：

```bash
# 1. 验证当前 openEuler 发行版与内核架构 (x86_64 / aarch64 / riscv64)
cat /etc/os-release && uname -m

# 2. 从 openEuler 官方软件源安装原生 Rust 编译器、链接器与性能剖析组件
sudo dnf -y install rust cargo gcc make binutils perf gdb

# 3. 在完全断网模式 (--offline) 下编译全工作空间 Release 二进制并执行全部 294 项测试
cargo build --workspace --release --offline --bin simcore
cargo test --workspace --release --offline

# 4. 一键运行十阶教学实验全系统验证 + 香山风格 DiffTest 逐提交黄金锁步比对 (87,939 次提交 0 偏差)
./target/release/simcore lab --verify-all --difftest
```

---

## 3. 无头 SSH 多窗格终端调试座舱 (`simcore tui`)

针对高校 openEuler 远程实验云主机通常仅向学生开放 `SSH (:22)` 端口、无 X11/Wayland 桌面环境的典型场景，`simcore-cli` 原生内置了零 `ncurses` 外部库依赖的 **ANSI 多窗格交互式终端座舱 `simcore tui`**：

- **五区同屏实时呈现**：在一个标准 `80x24+` SSH 终端内同步渲染 **顶部周期/特权级/SoftTLB/4-Wide OoO IPC 遥测栏**、**32 个 GPR 与核心特权 CSR 高亮窗格**、**当前 PC 上下文反汇编与断点窗格**、**Sv39 页表区间合并 / 物理内存十六进制检视窗格** 以及 **UART0 串口输出台**。
- **完整时间旅行与微架构交互命令集**：

| `simcore tui` 命令 | 功能说明 |
| :--- | :--- |
| `s [N]` / 直接回车 | 正向单步执行 `1` 或 `N` 个周期，实时高亮发生变化的寄存器 |
| **`b [N]`** | **4KB 脏页增量时间旅行逆向单步/多步倒退**，瞬间恢复历史寄存器与内存 |
| **`trap`** | **一键逆向回退至最近一次异常/缺页/中断触发前一瞬**（排障 `Lab 10` CoW 缺页利器） |
| `r [N]` | 连续运行至命中硬件断点、停机或达到 `N` 周期 |
| `bp <addr>` / `delbp <addr>` | 动态设置或移除硬件 PC 断点（如 `bp 0x80000080`） |
| `hart <0..7>` | 在多核 SMP 模式下即时切换当前观测的硬件线程 |
| `pt` / `mem <addr>` | 切换检视无副作用重构的 `Sv39` 页表映射或指定物理内存区 |
| **`ooo`** | 渲染 **4-Wide 乱序超标量核 (`ROB=64, PRF=96, LSQ=16`)** 阶段时间轴与 `STLF` 统计 |
| `reset` / `q` | 复位机器至初始上电状态 / 退出终端座舱 |

```bash
# 交互式 SSH 会话直接进入 Lab 10 (Sv39 按需调页与写时复制) 多窗格终端调试
./target/release/simcore tui lab10_cow_demand_paging

# 非交互式脚本/CI 批处理模式 (--cmds 分号分隔命令流)
./target/release/simcore tui lab9_rva23_sstc --cmds "s 5; b 2; ooo; pt; q"
```

---

## 4. 标准 openEuler RPM 打包规范详解 (`simcore.spec`)

[`packaging/openeuler/simcore.spec`](../packaging/openeuler/simcore.spec) 严格遵循 openEuler RPM 规范：
- **多架构原生支持**：`ExclusiveArch: x86_64 aarch64 riscv64`；
- **开源许可合规**：`License: MulanPSL-2.0 AND CC-BY-SA-4.0`；
- **全离线构建与强门禁**：`%build` 与 `%check` 均启用 `--offline`，将二进制与前端/十阶实验安装至 `/usr/bin/simcore` 与 `/usr/share/simcore/{web,labs}`。

```bash
./packaging/openeuler/install_openeuler.sh rpm
sudo dnf -y localinstall target/rpmbuild/RPMS/$(uname -m)/simcore-0.1.0-1*.rpm
```

---

## 5. openEuler 24.03 LTS 多阶段安全容器交付 (`Dockerfile.openeuler`)

[`packaging/openeuler/Dockerfile.openeuler`](../packaging/openeuler/Dockerfile.openeuler) 基于官方 `openeuler/openeuler:24.03-lts` 构建最小化非特权生产镜像：

```mermaid
flowchart LR
    subgraph S1["Stage 1: builder (openeuler:24.03-lts)"]
        B1["dnf install rust cargo gcc binutils"] --> B2["cargo test --workspace --release"]
        B2 --> B3["cargo build --release && strip simcore"]
    end

    subgraph S2["Stage 2: runtime (openeuler:24.03-lts 最小化运行层)"]
        R1["安装 perf + 创建非特权用户 simcore (/sbin/nologin)"]
        R2["拷贝 /usr/bin/simcore 与 /usr/share/simcore/{web,labs}"]
        R3["暴露 :8080 (Studio) 与 :1234 (GDB RSP)\n配置 15s /api/state HTTP 健康探针"]
        R1 --> R2 --> R3
    end

    B3 -->|"仅复制剥离后的精简产物"| R2
```

```bash
docker build -f packaging/openeuler/Dockerfile.openeuler -t simcore:openeuler-24.03 .
docker run --rm -p 8080:8080 -p 1234:1234 simcore:openeuler-24.03
docker run --rm simcore:openeuler-24.03 lab --verify-all --difftest
```

---

## 6. 一键自动化构建与部署工具链 (`install_openeuler.sh`)

[`packaging/openeuler/install_openeuler.sh`](../packaging/openeuler/install_openeuler.sh) 自动识别 `/etc/os-release` 中的 `openEuler` 环境，支持 `deps`、`build`、`install`、`rpm`、`perf-bench` 与 `all` 六大子命令；配合跨平台评测器 [`packaging/openeuler/run_benchmarks.py`](../packaging/openeuler/run_benchmarks.py)，可一键输出十阶实验锁步报告与六大性能基准表。

---

## 7. 宿主机 Linux `perf` 与客户机火焰图/Roofline 双层协同剖析

SimCore 将 **openEuler 宿主机硬件 PMU（Linux `perf`）** 与 **客户机白盒剖析器（`FlameGraph` + `Berkeley Roofline` + `Perfetto` + `Kanata`）** 深度打通：

```mermaid
flowchart TB
    subgraph GUEST["上层：RISC-V 客户机内核与微架构白盒视图 (SimCore 内置剖析)"]
        G1["ExecutionProfiler & Roofline: 交互式 SVG 火焰图 + L1/L2/DRAM 双对数 Roofline 屋顶图"]
        G2["Pipeline & Frontier: 4-Wide OoO (2.729 IPC) / TAGE MPKI / RPT 污染率 / Kanata v0004"]
        G3["SimProbe VM: 零开销捕获客户机 Trap / CoW 缺页 / Syscall 对数延迟直方图"]
    end

    subgraph ENGINE["中间层：SimCore 执行引擎 (运行于 openEuler 24.03 LTS 用户态)"]
        E1["Coupled SoftTLB (uITLB/uDTLB) + 宏操作融合超循环 (324.86-368.58 MIPS, 17.30x)"]
    end

    subgraph HOST["下层：openEuler 宿主机内核与硬件 PMU 视图 (Linux perf 子系统)"]
        H1["perf stat: 量化 SoftTLB + 宏操作超循环对宿主机 x86_64 / Kunpeng 分支预测与 IPC 的提升"]
        H2["perf record -g: 采样 try_exec_cached_block 超循环宿主热点指令流"]
    end

    GUEST --> ENGINE --> HOST
```

```bash
# 联合采集 openEuler 宿主机 PMU 指标与客户机火焰图 / Berkeley Roofline 图谱
perf stat -e cycles,instructions,cache-references,cache-misses,branches,branch-misses \
    ./target/release/simcore run labs/lab7_branch_locality/kernel.S --pipeline ooo \
    --flamegraph guest_flame.svg --roofline guest_roofline.svg --kanata guest_pipe.kanata
```

---

## 8. 高校 openEuler 云原生系统实验室规模化部署方案

在一台标准 32 核 / 64 GiB 内存的 **openEuler 24.03 LTS 鲲鹏或 x86_64 教学服务器**上，SimCore 支持两种高并发开课模式：
1. **SSH 轻量直连模式（`simcore tui`）**：百名学生通过校园网 SSH 登录各自受限账户直接运行 `simcore tui`，零端口映射、单进程常驻内存不足 **15 MiB**；
2. **容器化 Web 工作台模式（`simcore serve`）**：按学号拉起非特权容器实例，零本地安装即可在浏览器完成 `SysC -O3` 编译、双图同屏 `FlameGraph + Roofline` 剖析与十阶实验自动评测。
