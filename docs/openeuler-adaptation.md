# SimCore 面向 openEuler 24.03 LTS 开源操作系统深度适配与部署指南

> **适配目标平台**：openEuler 22.03 LTS SP3/SP4、**openEuler 24.03 LTS**（支持 `x86_64`、鲲鹏 `aarch64`、`riscv64` 全架构）  
> **开发高校与团队**：复旦大学 `SimCore` 团队（`T2026102469913154`）  
> **打包与脚本路径**：[`packaging/openeuler/`](../packaging/openeuler)

---

## 目录

1. [openEuler 适配定位与原生架构优势](#1-openeuler-适配定位与原生架构优势)
2. [零外部依赖离线构建机制（EulerMaker / OBS 沙箱兼容）](#2-零外部依赖离线构建机制eulermaker--obs-沙箱兼容)
3. [标准 openEuler RPM 打包规范详解 (`simcore.spec`)](#3-标准-openeuler-rpm-打包规范详解-simcorespec)
4. [openEuler 24.03 LTS 多阶段安全容器交付 (`Dockerfile.openeuler`)](#4-openeuler-2403-lts-多阶段安全容器交付-dockerfileopeneuler)
5. [一键自动化构建与部署工具链 (`install_openeuler.sh`)](#5-一键自动化构建与部署工具链-install_openeulersh)
6. [宿主机 Linux `perf` 与客户机火焰图/Perfetto 双层协同剖析](#6-宿主机-linux-perf-与客户机火焰图perfetto-双层协同剖析)
7. [高校 openEuler 云原生系统实验室规模化部署方案](#7-高校-openeuler-云原生系统实验室规模化部署方案)

---

## 1. openEuler 适配定位与原生架构优势

《2026 全国大学生计算机系统能力大赛操作系统设计赛华东区域赛技术方案》鼓励参赛团队基于 **openEuler** 等国产开源操作系统开发高质量系统模拟器与调试剖析工具。在真实的 openEuler 服务器、鲲鹏算力节点与高校信创实验机房中，传统系统模拟器往往面临三大落地阻碍：

1. **复杂的桌面图形库与第三方依赖冲突**：诸如 Ripes 强依赖高版本 Qt6 图形栈，QEMU 与 gem5 依赖数十个 C/Python 开发库，在最小化安装的 openEuler Server 节点上编译耗时长、依赖冲突频发；
2. **断网构建环境下的供应链壁垒**：常规 Rust 工程依赖上百个 `crates.io` 第三方包，在企业内网、高校隔离考场或 openEuler 官方 **EulerMaker / Open Build Service (OBS)** 禁网构建沙箱中难以直接通过源码审计；
3. **跨宿主指令集可移植性问题**：部分模拟器内嵌平台相关的 C/汇编 JIT 代码或未对齐裸指针转换，从 `x86_64` 迁移至 **鲲鹏 `aarch64`** 或 **openEuler `riscv64`** 时易出现字节序与内存对齐崩溃。

**SimCore 的 openEuler 原生设计对策**：
- **100% 纯标准库 Safe Rust（`#![forbid(unsafe_code)]`）**：仅依赖 openEuler 官方 `everything` / `OS` 仓库原生自带的 `rust` 与 `cargo` 软件包，无需连接任何外部包源即可 `--offline` 原生编译；
- **三大主流架构字节级一致**：全部整数、ELF64、VirtIO 与大端序 FDT 设备树序列化均使用显式 `from_le_bytes` / `to_be_bytes` 编写，在 openEuler `x86_64`、鲲鹏 `aarch64` 与 `riscv64` 上产出 100% 确定性一致的模拟结果；
- **无头服务端 + 零 CDN 浏览器工作台**：单进程 `simcore serve` 直接在无图形界面的 openEuler 云主机上提供完整可视化体验，并遵循木兰宽松许可证第 2 版（`MulanPSL-2.0`），与 openEuler 社区开源治理体系天然契合。

---

## 2. 零外部依赖离线构建机制（EulerMaker / OBS 沙箱兼容）

在 openEuler 22.03 LTS 或 **openEuler 24.03 LTS** 环境中，从裸系统安装编译器到完成全工作空间 9 大 Crate 编译与自动化测试仅需以下标准步骤：

```bash
# 1. 验证当前 openEuler 发行版与内核架构 (x86_64 / aarch64 / riscv64)
cat /etc/os-release
uname -m

# 2. 从 openEuler 官方软件源安装原生 Rust 编译器、链接器与性能剖析组件
sudo dnf -y install rust cargo gcc make binutils perf gdb

# 3. 在完全断网模式 (--offline) 下编译全工作空间 Release 二进制
cargo build --workspace --release --offline --bin simcore

# 4. 在离线模式下执行全部 9 个 Crate 的单元测试、集成测试与文档测试
cargo test --workspace --release --offline

# 5. 一键运行八阶教学实验全系统验证 + 香山风格 DiffTest 逐指令黄金锁步比对
./target/release/simcore lab --verify-all --difftest
```

由于全仓 `Cargo.toml` 外部依赖表严格为空，Cargo 不会发起任何针对 `crates.io` 或 GitHub 的外部网络请求，完整Release 编译在主流 8 核 openEuler 主机上仅需 **10～20 秒**，产出单一静态自包含可执行文件 `target/release/simcore`（剥离符号后体积仅数 MB）。

---

## 3. 标准 openEuler RPM 打包规范详解 (`simcore.spec`)

为支持将 SimCore 纳入高校软件源或提交至 openEuler 社区仓库，项目在 [`packaging/openeuler/simcore.spec`](../packaging/openeuler/simcore.spec) 中提供了严格遵循 openEuler RPM 打包规范的 Spec 文件：

| Spec 关键段落 | 配置内容与 openEuler 规范合规设计 |
| :--- | :--- |
| **元数据与许可** | `Name: simcore`、`Version: 0.1.0`、`License: MulanPSL-2.0 AND CC-BY-SA-4.0`（中英文双语 `Summary` 与 `%description`） |
| **多架构声明** | `ExclusiveArch: x86_64 aarch64 riscv64` —— 原生覆盖通用服务器、华为鲲鹏处理器及 RISC-V 原生宿主平台 |
| **构建与推荐依赖** | `BuildRequires: rust >= 1.70, cargo, gcc, binutils`；软推荐 `Recommends: perf, gdb` 赋能双层剖析与远程调试 |
| **`%build` 离线编译** | 执行 `RUSTFLAGS="%{?build_rustflags}" cargo build --workspace --release --offline --bin simcore`，自动继承 openEuler 安全编译标志 |
| **`%check` 质量门禁** | 构建期强制运行 `cargo test --workspace --release --offline`，任何单测或集成测试失败将自动阻断 RPM 产出 |
| **`%install` 标准布局** | 二进制安装至 `/usr/bin/simcore`；前端与八阶实验安装至 `/usr/share/simcore/{web,labs}`；许可证与大纲归档至标准 `%license` / `%doc` 目录 |

### 构建与安装验证流程

```bash
# 使用一键脚本自动通过 git archive 导出纯净源码包并调用 rpmbuild 生成二进制与源码 RPM
./packaging/openeuler/install_openeuler.sh rpm

# 安装构建产出的 openEuler 原生 RPM 包（以 x86_64 或 aarch64 为例）
sudo dnf -y localinstall target/rpmbuild/RPMS/$(uname -m)/simcore-0.1.0-1*.rpm

# 验证系统级文件安装完整性与直接运行
rpm -ql simcore
simcore lab --verify-all --difftest
```

---

## 4. openEuler 24.03 LTS 多阶段安全容器交付 (`Dockerfile.openeuler`)

针对云原生实验平台与赛事标准化复现评审，[`packaging/openeuler/Dockerfile.openeuler`](../packaging/openeuler/Dockerfile.openeuler) 基于官方基础镜像 `openeuler/openeuler:24.03-lts` 设计了生产级两阶段容器构建流水线：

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

### 容器构建与多模式运行命令

```bash
# 1. 在项目根目录构建 openEuler 24.03 LTS 容器镜像
docker build -f packaging/openeuler/Dockerfile.openeuler -t simcore:openeuler-24.03 .

# 2. 模式 A：启动 Web 可视化教学工作台 (:8080) 与 GDB 调试服务 (:1234)
docker run --rm -p 8080:8080 -p 1234:1234 simcore:openeuler-24.03

# 3. 模式 B：在一次性隔离容器中执行八阶实验 DiffTest 锁步回归评测
docker run --rm simcore:openeuler-24.03 lab --verify-all --difftest

# 4. 模式 C：在容器内运行微架构与编译器量化基准评测
docker run --rm simcore:openeuler-24.03 bench
```

---

## 5. 一键自动化构建与部署工具链 (`install_openeuler.sh`)

为方便评审专家与机房管理员快速操作，[`packaging/openeuler/install_openeuler.sh`](../packaging/openeuler/install_openeuler.sh) 自动检测 `/etc/os-release` 中的 `ID="openEuler"` 与硬件架构，封装了完整的生命周期子命令：

| 子命令 | 执行动作说明 |
| :--- | :--- |
| `./install_openeuler.sh deps` | 调用 `dnf` 自动安装 `rust`、`cargo`、`gcc`、`rpm-build`、`rpmdevtools` 与 `perf` |
| `./install_openeuler.sh build` | 编译 Release 版本 `simcore` 并运行全工作空间单元与集成测试套件 |
| `./install_openeuler.sh install` | 将可执行程序与 `web/`、`labs/` 资源标准化安装至 `/usr/bin` 与 `/usr/share/simcore`（支持 `PREFIX` 覆盖） |
| `./install_openeuler.sh rpm` | 利用 `git archive` 生成零污染源码包（自动排除构建缓存与非追踪文件）并构建标准 RPM 包 |
| `./install_openeuler.sh perf-bench` | 调用 openEuler 内核 `perf stat` 硬件性能计数器包裹 `simcore bench` 进行双层性能采集 |
| `./install_openeuler.sh all` | 串行执行原生编译、全量测试与 RPM 打包全流程验证 |

同时，跨平台自动化评测脚本 [`packaging/openeuler/run_benchmarks.py`](../packaging/openeuler/run_benchmarks.py) 支持在 openEuler 及通用 Python 3 环境中一键驱动编译、八阶实验锁步验证与基准报表生成。

---

## 6. 宿主机 Linux `perf` 与客户机火焰图/Perfetto 双层协同剖析

作为运行在 openEuler 之上的系统模拟器工具，SimCore 打通了**宿主机硬件性能监控单元（openEuler Linux `perf` PMU）**与**客户机 RISC-V 微架构/OS 剖析器（`simcore-trace` + `simcore-frontier`）**的双层联合诊断链路：

```mermaid
flowchart TB
    subgraph GUEST["上层：RISC-V 客户机内核与微架构白盒视图 (SimCore 内置剖析)"]
        G1["ExecutionProfiler: 客户机函数级交互式 SVG 火焰图 & Perfetto 多核时间轴"]
        G2["simcore-frontier: TAGE MPKI / RPT 预取覆盖率与污染率 / Kanata v0004 流水线"]
        G3["SimProbe VM: 零开销捕获客户机 Trap / Syscall / TLB Miss 对数延迟直方图"]
    end

    subgraph ENGINE["中间层：SimCore 执行引擎 (运行于 openEuler 24.03 LTS 用户态)"]
        E1["Basic-Block DecodeCache (2048 槽直接映射 + 双纪元失效) vs 无缓存参考解释器"]
    end

    subgraph HOST["下层：openEuler 宿主机内核与硬件 PMU 视图 (Linux perf 子系统)"]
        H1["perf stat: 采集宿主 x86_64 / Kunpeng aarch64 真实 IPC、L1/LLC 缺失率与分支误预测"]
        H2["perf record -g: 采样 step_hart_once / DecodeCache::try_step_cursor 宿主热点函数"]
    end

    GUEST --> ENGINE --> HOST
```

### 双层协同剖析实战工作流

```bash
# 1. 使用 openEuler perf stat 量化 DecodeCache 开启前后对宿主机真实硬件分支误预测与 IPC 的改善
perf stat -e cycles,instructions,cache-references,cache-misses,branches,branch-misses \
    ./target/release/simcore run labs/lab7_branch_locality/kernel.S \
    --flamegraph guest_lab7.svg --perfetto guest_lab7.json --kanata guest_lab7.kanata

# 2. 对照启用 --no-decode-cache 时的宿主机 PMU 指标变化
perf stat -e cycles,instructions,branches,branch-misses \
    ./target/release/simcore run labs/lab7_branch_locality/kernel.S --no-decode-cache

# 3. 使用 perf record 采集模拟器自身在 openEuler 内核与用户态的符号级调用栈
perf record -F 999 -g -- ./target/release/simcore bench
perf report --stdio
```

通过这一双层透视方法，系统开发者既能从 `guest_lab7.svg` 与 `guest_lab7.kanata` 中观察客户机 RISC-V 指令流的微架构瓶颈，又能从 openEuler `perf` 硬件计数器中验证模拟器 `DecodeCache` 如何有效降低宿主机解释分发循环（Dispatch Loop）的间接跳转误预测率与指令缓存压力。

---

## 7. 高校 openEuler 云原生系统实验室规模化部署方案

依托轻量级单二进制与零外部 CDN 架构，SimCore 可在一台标准 32 核 / 64 GiB 内存的 **openEuler 24.03 LTS 鲲鹏或 x86_64 教学服务器**上同时支撑 **100+ 名学生并发在线实验**：

1. **客户端零安装（Browser-Only Access）**：学生端无需安装虚拟机、无需配置交叉编译链，仅凭校园网浏览器访问分配的容器端口即可使用完整的 `SysC` 在线编译、双遍汇编、时间旅行调试、Sv39 页表透视与火焰图下载。
2. **每生一实例安全隔离**：教学平台按学号动态拉起非特权 `simcore:openeuler-24.03` 容器实例（每个空闲/单步交互实例常驻内存低于 **25 MiB**），即使学生在容器内编写死循环内核或触发全内存页故障，亦由 `max_cycles` 预算门限与 openEuler `cgroups v2` 双重隔离，绝不影响相邻实例。
3. **全离线校园内网与自动批改闭环**：机房断网考试环境下，`SimCore Studio` 零外部请求稳定运行；课后流水线在 openEuler Runner 中批量调用 `simcore lab --verify-all --difftest` 自动汇总全班评测报告，构建起从 openEuler 底座、系统工具研发到创新实验教学的完整生态闭环。
