# SimCore 面向 openEuler 24.03 LTS 开源操作系统适配与部署指南

> **适配目标平台**：openEuler 22.03 LTS SP3/SP4、**openEuler 24.03 LTS**（支持 `x86_64`、鲲鹏 `aarch64`、`riscv64` 架构）  
> **开发高校与团队**：复旦大学 `SimCore` 团队（`T2026102469913154`）  
> **打包与脚本路径**：[`packaging/openeuler/`](../packaging/openeuler)

---

## 目录

1. [openEuler 适配定位与工程选型](#1-openeuler-适配定位与工程选型)
2. [零外部依赖离线构建机制（EulerMaker / OBS 沙箱兼容）](#2-零外部依赖离线构建机制eulermaker--obs-沙箱兼容)
3. [无头 SSH 多窗格终端调试座舱 (`simcore tui`)](#3-无头-ssh-多窗格终端调试座舱-simcore-tui)
4. [标准 openEuler RPM 打包规范详解 (`simcore.spec`)](#4-标准-openeuler-rpm-打包规范详解-simcorespec)
5. [openEuler 24.03 LTS 多阶段容器交付 (`Dockerfile.openeuler`)](#5-openeuler-2403-lts-多阶段容器交付-dockerfileopeneuler)
6. [自动化构建与评测工具链 (`install_openeuler.sh` & `Makefile`)](#6-自动化构建与评测工具链-install_openeulersh--makefile)
7. [宿主机 Linux `perf` 与客户机火焰图/Roofline 双层协同剖析](#7-宿主机-linux-perf-与客户机火焰图roofline-双层协同剖析)
8. [高校 openEuler 云实验机房规模化部署方案](#8-高校-openeuler-云实验机房规模化部署方案)

---

## 1. openEuler 适配定位与工程选型

《2026 全国大学生计算机系统能力大赛操作系统设计赛华东区域赛技术方案》鼓励参赛团队基于 **openEuler** 等开源操作系统开发系统模拟器与调试剖析工具。在 openEuler 服务器节点、鲲鹏算力平台与高校实验机房环境中，系统教学模拟器通常面临三项实际工程问题：

1. **桌面图形库与复杂构建依赖**：Ripes 依赖高版本 Qt6 图形库，难以在最小化安装的 openEuler Server 纯 SSH 节点上直接运行；QEMU 与 gem5 依赖较多 C/Python 开发包，初次编译时间较长。
2. **离线构建沙箱的网络隔离限制**：常规 Rust 项目依赖较多 `crates.io` 第三方库，在校园隔离内网或 openEuler **EulerMaker / Open Build Service (OBS)** 禁网构建环境中需要额外维护庞大的源码 vendor 目录。
3. **多宿主架构字节序与对齐一致性**：在 `x86_64`、**鲲鹏 `aarch64`** 与 **openEuler `riscv64`** 之间迁移时，非对齐裸指针强转容易引发未定义行为。

**SimCore 的适配设计取舍**：
- **纯标准库 Safe Rust（`#![forbid(unsafe_code)]`）**：10 个工作空间 Crate 仅依赖 openEuler 官方源提供的原生 `rust` 与 `cargo` 软件包，可在无网络环境下直接通过 `--offline` 构建。
- **跨架构确定性访存**：全部整数、ELF64、VirtIO 与大端序 FDT 设备树编码均通过标准库 `from_le_bytes` / `to_be_bytes` 实现，在 `x86_64`、`aarch64` 与 `riscv64` 上保持一致的执行结果；耦合式 `SoftTLB + 宏指令融合超循环` 在 2 vCPU Xeon Platinum 8259CL Linux 上实测达到 **`159.30–167.49 MIPS`**（`openEuler 24.03 LTS` 容器内实测 **`124.88–131.79 MIPS`**）。
- **双态零依赖交互界面（`SimCore Studio` Web + `simcore tui` 纯 SSH 终端座舱）**：既可通过 HTTP 端口提供零外部 CDN 浏览器工作台（支持 `/usr/share/simcore/web` RPM 标准路径自动解析），也可在仅开放 SSH 的远程节点中直接运行 **`simcore tui`** 多窗格终端调试器。

---

## 2. 零外部依赖离线构建机制（EulerMaker / OBS 沙箱兼容）

在 openEuler 22.03 LTS 或 **openEuler 24.03 LTS** 环境中，从安装系统编译器到完成全工作空间 10 个 Crate 编译、单元测试、十一阶实验锁步验证与差分模糊测试的完整命令如下：

```bash
# 1. 查看当前 openEuler 发行版与内核架构 (x86_64 / aarch64 / riscv64)
cat /etc/os-release && uname -m

# 2. 从 openEuler 官方软件源安装原生 Rust 工具链与性能剖析组件
sudo dnf -y install rust cargo gcc make binutils perf gdb

# 3. 在离线模式 (--offline) 下编译 Release 二进制并运行全部 369 项单元/集成/文档测试
cargo build --workspace --release --offline --bin simcore
cargo test --workspace --release --offline

# 4. 运行十一阶教学实验全系统验证 + DiffTest 逐提交黄金锁步比对 (91,570 次提交 0 偏差)
./target/release/simcore lab --verify-all --difftest

# 5. 运行受约束随机指令流差分模糊测试 (200x1000: 194,462 条退休指令 0 偏差)
./target/release/simcore fuzz --cases 200 --steps 1000
```

---

## 3. 无头 SSH 多窗格终端调试座舱 (`simcore tui`)

针对高校 openEuler 远程实验云主机通常仅开放 `SSH (:22)` 端口、不配置远程桌面的场景，`simcore-cli` 内置了不依赖外部 `ncurses` 库的 **ANSI 多窗格交互式终端座舱 `simcore tui`**：

- **五区同屏布局**：在标准 SSH 终端内同步渲染 **顶部周期/特权级/SoftTLB/4-Wide OoO IPC 遥测栏**、**32 个 GPR 与核心特权 CSR 窗格**、**当前 PC 上下文反汇编与断点窗格**、**Sv39/Sv48 页表区间合并或物理内存检视窗格** 以及 **UART0 串口输出台**。
- **交互式与批处理命令集**：

| `simcore tui` 命令 | 功能说明 |
| :--- | :--- |
| `s [N]` / 直接回车 | 正向单步执行 `1` 或 `N` 个周期，高亮显示发生变化的寄存器 |
| **`b [N]`** | **4KB 脏页增量时间旅行逆向单步/多步倒退**，恢复历史寄存器与内存状态 |
| **`trap`** | **逆向回退至最近一次异常/缺页/中断触发前一瞬**（便于定位 `Lab 10` CoW 缺页现场） |
| `r [N]` / `c` | 连续运行至命中硬件断点、停机或达到 `N` 周期 |
| `bp <addr>` / `delbp <addr>` | 动态设置或移除硬件 PC 断点（如 `bp 0x80000080`） |
| `hart <0..7>` | 在多核 SMP 模式下切换当前观测的硬件线程 |
| `pt` / `mem <addr>` | 无副作用检视 `Sv39` / `Sv48` 多级页表映射或指定物理内存区 |
| **`ooo`** | 查看 **4-Wide 乱序超标量核 (`ROB=64, PRF=96, LSQ=16`)** 阶段时间轴与 `STLF` 统计 |
| `reset` / `q` | 复位机器至初始上电状态 / 退出终端座舱 |

```bash
# 交互式 SSH 会话进入 Lab 11 (Sv48 四级页表 + Zbs + VirtIO-RNG) 多窗格终端调试
./target/release/simcore tui lab11_sv48_virtio_rng

# 非交互式脚本/CI 批处理模式 (--cmds 分号分隔命令流)
./target/release/simcore tui lab11_sv48_virtio_rng --cmds "c; pt; q"
```

---

## 4. 标准 openEuler RPM 打包规范详解 (`simcore.spec`)

[`packaging/openeuler/simcore.spec`](../packaging/openeuler/simcore.spec) 按照 openEuler RPM 打包规范编写：
- **多架构声明**：`ExclusiveArch: x86_64 aarch64 riscv64`；
- **开源许可合规**：`License: MulanPSL-2.0 AND CC-BY-SA-4.0`；
- **离线构建与自动测试门禁**：`%build` 与 `%check` 均开启 `--offline`，将二进制与静态资源标准化安装至 `/usr/bin/simcore` 与 `/usr/share/simcore/{web,labs,simos}`（`simcore serve` 自动识别 `SIMCORE_SHARE_DIR` 与 `/usr/share/simcore/web` 路径）。

```bash
./packaging/openeuler/install_openeuler.sh rpm
sudo dnf -y localinstall target/rpmbuild/RPMS/$(uname -m)/simcore-0.1.0-1*.rpm
```

---

## 5. openEuler 24.03 LTS 多阶段容器交付 (`Dockerfile.openeuler`)

[`packaging/openeuler/Dockerfile.openeuler`](../packaging/openeuler/Dockerfile.openeuler) 基于官方 `openeuler/openeuler:24.03-lts` 构建最小化非特权运行镜像：

```mermaid
flowchart LR
    subgraph BUILDER["构建阶段: builder (openeuler:24.03-lts)"]
        B1["dnf install rust cargo gcc binutils"] --> B2["cargo test --workspace --release"]
        B2 --> B3["cargo build --release && strip simcore"]
    end

    subgraph RUNTIME["运行阶段: runtime (openeuler:24.03-lts 精简镜像)"]
        R1["安装 perf + 创建非特权用户 simcore (/sbin/nologin)"]
        R2["拷贝 /usr/bin/simcore 与 /usr/share/simcore/{web,labs,simos}"]
        R3["暴露 :8080 (Studio) 与 :1234 (GDB RSP)\n配置 15s /api/state HTTP 健康检查"]
        R1 --> R2 --> R3
    end

    B3 -->|"复制剥离后的编译产物"| R2
```

```bash
docker build -f packaging/openeuler/Dockerfile.openeuler -t simcore:openeuler-24.03 .
docker run --rm -p 8080:8080 -p 1234:1234 simcore:openeuler-24.03
docker run --rm simcore:openeuler-24.03 lab --verify-all --difftest
docker run --rm simcore:openeuler-24.03 fuzz --cases 200 --steps 1000
docker run --rm simcore:openeuler-24.03 bench
```

> **`openEuler 24.03 LTS` 容器离线实测记录**：在 `openeuler/openeuler:24.03-lts` 容器内通过官方源原生 `rustc 1.82.0` / `cargo 1.82.0` 执行 `cargo test --workspace --release --offline`、`cargo build --release --offline --bin simcore` 与 `simcore lab --verify-all --difftest` 一次性通过（`11/11` 实验、`91,570` 锁步提交 `0` 偏差、`200x1000` 差分 Fuzz `194,462` 指令 `0` 偏差，容器内 `simcore bench` 实测 Sv39 超循环 `124.88 MIPS` / `17.00x`、Bare 超循环 `131.79 MIPS` / `14.34x`）。

---

## 6. 自动化构建与评测工具链 (`install_openeuler.sh` & `Makefile`)

仓库根目录 [`Makefile`](../Makefile) 与 [`packaging/openeuler/install_openeuler.sh`](../packaging/openeuler/install_openeuler.sh) 封装了常用工程目标（`make release`、`make test`、`make labs`、`make bench`、`make tui`、`make verify`、`make rpm`、`make docker`），配合 [`packaging/openeuler/run_benchmarks.py`](../packaging/openeuler/run_benchmarks.py) 与 [`scripts/verify_contest_ready.py`](../scripts/verify_contest_ready.py) 支持本地与 `.gitlab-ci.yml` 持续集成流水线自动核验。

---

## 7. 宿主机 Linux `perf` 与客户机火焰图/Roofline 双层协同剖析

SimCore 支持将 **openEuler 宿主机硬件 PMU（Linux `perf`）** 与 **客户机白盒剖析器（`FlameGraph` + `Berkeley Roofline` + `Perfetto` + `Kanata`）** 结合使用：

```mermaid
flowchart TB
    subgraph GUEST["上层：RISC-V 客户机内核与微架构白盒视图 (SimCore 内置剖析)"]
        G1["ExecutionProfiler & Roofline: SVG 火焰图 + L1/L2/DRAM 双对数 Roofline 屋顶图"]
        G2["Pipeline & Frontier: 4-Wide OoO (2.721 IPC) / TAGE MPKI / RPT 污染率 / Kanata v0004"]
        G3["SimProbe VM: 零客户机开销采集 Trap / CoW 缺页 / Syscall 对数延迟直方图"]
    end

    subgraph ENGINE["中间层：SimCore 执行引擎 (运行于 openEuler 24.03 LTS 用户态)"]
        E1["Coupled SoftTLB (uITLB/uDTLB) + 宏指令融合超循环 (124.88-167.49 MIPS)"]
    end

    subgraph HOST["下层：openEuler 宿主机内核与硬件 PMU 视图 (Linux perf 子系统)"]
        H1["perf stat: 观测 SoftTLB + 宏指令超循环对宿主机 x86_64 / Kunpeng 分支预测与 IPC 的影响"]
        H2["perf record -g: 采样 try_exec_cached_block 超循环宿主热点函数"]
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

## 8. 高校 openEuler 云实验机房规模化部署方案

在一台 32 核 / 64 GiB 内存的 **openEuler 24.03 LTS 鲲鹏或 x86_64 教学服务器**上，可根据机房网络条件选择两种部署模式：
1. **SSH 终端直连模式（`simcore tui`）**：学生通过校园网 SSH 登录受限账户直接运行 `simcore tui`，无需额外开放端口，单进程常驻内存低于 `15 MiB`。
2. **容器化 Web 工作台模式（`simcore serve`）**：按学号启动非特权容器实例，学生通过浏览器即可完成 `SysC -O3` 编译、双图同屏 `FlameGraph + Roofline` 分析与十一阶实验自测。
