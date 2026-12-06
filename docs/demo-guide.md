# SimCore 华东区域赛现场演示、视频录制脚本与评委答辩指南

> **赛事名称**：2026 全国大学生计算机系统能力大赛 · 操作系统设计赛（华东区域赛）— OS应用开发赛道  
> **参赛高校**：复旦大学 ｜ **赛队名称**：`SimCore` ｜ **队伍 ID**：`T2026102469913154`  
> **建议时长**：标准演示视频 `10–12 分钟` ｜ 区域赛现场演示 + 专家问答 `15 + 10 分钟`

---

## 目录

1. [演示前环境准备清单](#1-演示前环境准备清单)
2. [12 分钟实机演示与视频录制流程](#2-12-分钟实机演示与视频录制流程)
3. [常用演示命令速查表](#3-常用演示命令速查表)
4. [十道评委常见技术问题与应答参考](#4-十道评委常见技术问题与应答参考)

---

## 1. 演示前环境准备清单

在开始录制演示视频或进行现场展示前，建议完成以下检查：

1. **二进制构建与十一阶锁步验证检查**：
   ```bash
   cargo build --workspace --release
   ./target/release/simcore lab --verify-all --difftest
   ./target/release/simcore fuzz --cases 25 --steps 300
   ```
   确认本地 `127.0.0.1:8080`（Web 工作台）与 `127.0.0.1:1234`（GDB RSP 调试端口）处于空闲状态。
2. **双窗口分屏布局建议**：
   - **左半屏**：终端窗口（字号 `16pt–18pt`，用于执行 `simcore lab`、`simcore fuzz`、`simcore bench`、`simcore tui` 与 `gdb-multiarch`）；
   - **右半屏**：浏览器打开 `http://127.0.0.1:8080`（`SimCore Studio` 工作台）。
3. **离线运行验证**：可开启浏览器 DevTools `Network -> Offline`，确认 `SimCore Studio` 无外部 CDN 请求且交互响应正常。

---

## 2. 12 分钟实机演示与视频录制流程

```mermaid
flowchart LR
    M1["00:00-01:30\n背景定位与零依赖结构"] --> M2["01:30-03:30\n十一阶 DiffTest + Fuzz\n与 167 MIPS / OoO 基准"]
    M2 --> M3["03:30-05:30\nSysC -O0 vs -O3 (RVA23)\nCSE 与无分支代码对比"]
    M3 --> M4["05:30-07:15\nSv39/Sv48 + Sstc\n+ Lab 10 CoW 缺页恢复"]
    M4 --> M5["07:15-09:00\n743x 压缩 Time-Travel\n+ SSH TUI 与 GDB 逆向"]
    M5 --> M6["09:00-10:45\n4-Wide OoO + TAGE/RPT\n+ 双核 SMP MESI 状态"]
    M6 --> M7["10:45-12:00\n双图同屏 火焰图+Roofline\n与 SimOS / perf 协同"]
```

---

### 第 1 部分（`00:00 – 01:30`）：项目定位、工程取舍与纯 Safe Rust 结构核查

- **讲解要点**：介绍项目面向“编译原理 + 计算机体系结构 + 操作系统”实验教学痛点的设计初衷，说明选用 **10 个纯标准库 Rust Crate（零外部依赖、全仓 `#![forbid(unsafe_code)]`）** 的工程取舍与离线构建优势。
- **实机终端命令**：
  ```bash
  python3 scripts/verify_contest_ready.py --fast
  ```

---

### 第 2 部分（`01:30 – 03:30`）：十一阶实验 `DiffTest`、差分 `Fuzz` 与基准评测

- **讲解要点**：演示耦合式 `SoftTLB (uITLB/uDTLB)` + 宏指令融合超循环与无缓存多级页表参考机之间的逐提交 `DiffTest` 比对，涵盖 **11 个教学实验（`91,570` 次提交）** 与 **随机指令差分模糊测试 `simcore fuzz`（`200` 用例 / `194,462` 条指令）**。
- **实机终端命令**：
  ```bash
  ./target/release/simcore lab --verify-all --difftest
  ./target/release/simcore fuzz --cases 200 --steps 1000
  ./target/release/simcore bench
  ```
- **观测重点**：`11/11 Labs PASSED`（`0` 偏差）、`simcore fuzz` `200/200` 用例通过，以及 `simcore bench` 输出的 Linux 宿主机 Sv39 `159.30 MIPS`（`22.51x`）、裸机 `167.49 MIPS`（`18.75x`）、`4-Wide OoO` `2.721` IPC（`3.26x`）与 `743.2x` 快照压缩比。

---

### 第 3 部分（`03:30 – 05:30`）：`SysC` 编译器 `-O0` 与 `-O3 (RVA23)` 对照分析

- **实机交互步骤**：
  1. 终端启动服务：`./target/release/simcore serve --addr 127.0.0.1:8080 &`
  2. 在浏览器 `#tabSysC` 先以 **`-O0`** 编译 `Lab 8`（`446` 条 TAC IR，`5,404 B`），随后切换至 **`-O3 (RVA23)`** 重新编译：并排检视局部 `CSE` 将 TAC IR 减少至 `363` 条（`-18.6%`），后端生成 `Zba`（`sh2add/sh3add`）变址加法与 `Zicond`（`czero.eqz/nez`）无分支选择序列，`.text` 代码段缩减 `29.0%`、运行周期缩短 `27.5%`。

---

### 第 4 部分（`05:30 – 07:15`）：`Sv39/Sv48` 多级页表、`Sstc` 时钟与 `CoW` 缺页恢复

- **实机交互步骤**：
  1. 加载 **`Lab 10 (Sv39 CoW)`** 运行：展示 U 态先触发 `LoadPageFault (13)` 动态分配零页，随后写共享只读页触发 `StorePageFault (15)` 拷贝私有 4KiB 物理页并升级 `PTE_W`，父物理页内容保持不变；
  2. 加载 **`Lab 11 (Sv48 + Zbs + VirtIO-RNG)`** 运行：在虚存面板观察 **`Mode = Sv48`** 四级页表（`L3 -> L2 -> L1 -> L0`）合并映射 `0xFFFF_8000_8000_0000` 高半核空间及 `0x1000_2000` 硬件随机源采样结果。

---

### 第 5 部分（`07:15 – 09:00`）：`Time-Travel` 逆向排障、`simcore tui` 与 GDB 调试

- **实机交互步骤**：
  1. 在浏览器 `Lab 10` 中点击 **`回退至上次Trap`**，回到 `StorePageFault` 触发前的 `sd` 指令处，对比页表分裂前后的物理帧号；
  2. 在左半屏终端运行无头 SSH 多窗格终端座舱：
     ```bash
     ./target/release/simcore tui lab11_sv48_virtio_rng --cmds "c; pt; q"
     ```
     展示无需图形界面的五窗格 ANSI 界面、`Sv48` 页表视图与逆向单步命令。

---

### 第 6 部分（`09:00 – 10:45`）：`4-Wide OoO`、`TAGE`/`RPT` 与双核 `SMP MESI` 分析

- **实机交互步骤**：
  1. 加载 **`Lab 6`（双核 SMP 原子自旋锁）** 运行：切换 `Hart 0 / Hart 1`，在 `#tabMicroarch` 查看双核争用 `amoswap.w.aq/rl` 锁产生的 `934` 次 `BusRdX` 与 `1,123` 次 `MESI` 64B 乒乓失效；
  2. 在 `Lab 7 / Lab 8` 下对比 5 级顺序（`0.834` IPC）、双发射（`1.055` IPC）与 **`4-Wide OoO`（`2.721` IPC，消除 `7,720` 次 `WAR/WAW` 假相关、命中 `2,362` 次 `LSQ STLF` 转发）**，以及 Seznec `TAGE` `4.60` MPKI 与 Chen & Baer `RPT` `0.38%` 缓存污染率。

---

### 第 7 部分（`10:45 – 12:00`）：双图同屏 `SVG 火焰图 + Berkeley Roofline` 与 `SimOS` 演示

- **实机交互步骤**：
  1. 切换至 **`#tabFlamegraph`** 选择 **`双图同屏`**：同时查看内核符号 **SVG 火焰图** 与 **Berkeley 双对数 L1/L2/DRAM 三级带宽屋顶 `Roofline` `<svg>` 图谱**，导出 Perfetto `.json` 与 `Kanata\t0004` 轨迹；
  2. 在终端运行综合微内核示范工程 `./target/release/simcore run simos/kernel/simos_v1.S --difftest`，结合 openEuler 打包文件总结收尾。

---

## 3. 常用演示命令速查表

| 演示功能项 | 实机复现命令 |
| :--- | :--- |
| **1. 十一阶实验 + DiffTest 锁步验证** | `./target/release/simcore lab --verify-all --difftest` |
| **2. 受约束随机指令差分模糊测试** | `./target/release/simcore fuzz --cases 200 --steps 1000` |
| **3. 六项微架构与模拟吞吐率基准** | `./target/release/simcore bench --markdown bench_live.md` |
| **4. SysC `-O3 (RVA23)` 编译 IR 对比** | `./target/release/simcore cc labs/lab8_sysc_shell/kernel.sc -O3 -o lab8.elf --emit-ir --emit-asm` |
| **5. 启动可视化工作台 (`Lab 10 CoW`)** | `./target/release/simcore serve --addr 127.0.0.1:8080 --lab lab10_cow_demand_paging` |
| **6. openEuler 纯 SSH 多窗格终端座舱** | `./target/release/simcore tui lab11_sv48_virtio_rng --cmds "c; pt; q"` |
| **7. 运行 SimOS v1.0 综合微内核** | `./target/release/simcore run simos/kernel/simos_v1.S --pipeline ooo --difftest` |

---

## 4. 十道评委常见技术问题与应答参考

> 更详尽的 6 大类 30 道代码级问答卡片可参阅 [`presentation/judge-qa-30.md`](../presentation/judge-qa-30.md)。

### Q1：相比成熟的 QEMU 和教学工具 Ripes，SimCore 的定位差异在哪里？
**答**：QEMU 侧重全系统快速虚拟化但隐藏了流水线、重命名、MESI 与页表遍历过程；Ripes 侧重单核用户态五级流水线教学，不包含 M/S/U 特权级、Sv39/Sv48 硬件 MMU、缺页异常与多核 SMP。SimCore 面向高校“编译 + 体系结构 + OS”贯通教学需求，在支持 11 阶多核/CoW/Sv48 内核实验与 `SimOS v1.0` 运行的同时，白盒呈现 `SysC -O3` 编译 IR、4 发射乱序时序、多核 MESI 状态与时间旅行逆向回退。

### Q2：在纯 Safe Rust（`#![forbid(unsafe_code)]`）且无 JIT 的条件下，Sv39 分页模拟是如何达到 Linux `159.30 MIPS`（`22.51x` 加速）的？
**答**：主要消除两项开销：一是每核引入 `uITLB` 与读写分离 `uDTLB`，在硬件 PTW 完成权限、PMP 与 `A/D` 位更新后缓存页帧基址，避免每次访存重复遍历三级/四级物理内存页表；二是在基本块译码缓存构建时识别相邻惯用指令对融合为 `FusedOp`（`LiConst`、`AuipcAddi`、`ShiftLeftAdd`、`AddiBranchZero`），在超循环内批量顺序推进并统一结算时钟与缓存驻留世代统计。

### Q3：引入 `SoftTLB`、宏指令融合与 `DecodeCache` 后，如何验证没有引入特权级、PMP 或缺页恢复偏差？
**答**：除在 `sfence.vma`、`fence.i`、`satp/mstatus/pmp*` 写入、特权级切换与代码页桶写命中时同步冲刷对应快表/纪元外，项目内置了 `DiffTest` 锁步引擎与 `simcore-fuzz` 随机差分测试器。在 11 阶教学实验（`91,570` 次提交）、`200×1000` 随机差分 Fuzz（`194,462` 条指令，覆盖 `step_cycle` 与 `run_steps` 超循环）及 `SimOS` 套件（合计 **`690,239` 次提交**）上，快路径与禁用缓存的黄金参考解释器保持 `0` 偏差。

### Q4：4 发射乱序模型（`OooCoreSim`）建模了哪些硬件结构？其适用边界是什么？
**答**：`OooCoreSim` 建模了 96 项物理寄存器重命名（PRF + RAT）、64 项顺序退休 ROB、32 项动态发射队列（IQ）以及带存储到加载 1 周期旁路转发（STLF）和原子栅栏的 16 项 LSQ。在 `Lab 8` 负载上消除了 `7,720` 次 `WAR/WAW` 假相关、命中 `2,362` 次 STLF 转发，使 IPC 从 5 级流水的 `0.834` 提升至 `2.721`。需说明的是，该模型基于退休轨迹估算时序，不模拟错误分支路径上的投机访存副作用，定位于教学对比与算法瓶颈分析。

### Q5：`SysC` 编译器的 `-O3 (RVA23)` 做了哪些优化？如何防止优化破坏 MMIO 或栈帧正确性？
**答**：`-O3` 在跨块常量传播与强度削减基础上增加了基本块局部公共子表达式消除（`pass_local_cse`）、`Zba` 变址加法合成（`sh1/2/3add`）、无内存解引用/除零风险条件下的 `Zicond` 无分支选择转换（`czero.eqz/nez`）以及完整 `B` 扩展（`Zbb/Zbs`）内建原语。所有 `mmio_*` 与 `csr_*` 在 IR 中带有副作用屏障，且汇编窥孔器在大栈帧（$\ge 2048\text{B}$）下对 `t6` 执行前向活性扫描，避免误删有效地址加载。

### Q6：时间旅行逆向调试为何能取得 `743.2x` 压缩比？
**答**：`TimeTravelLog` 采用 4KiB 稀疏脏页写时差分检查点结合短距离确定性前向重放。在 `16 MiB` DRAM 的 `Lab 4` 负载中采集 58 个检查点时，仅记录相对基线被修改的栈页与内核数据页，总内存占用由全量拷贝的 `928 MiB` 降至 `1.25 MiB`（`743.2x` 压缩），回退时恢复最近检查点并重放百余条指令，延迟低于 `1` 毫秒。

### Q7：Berkeley `Roofline` 模型与 `TAGE`、`RPT` 在实验教学中如何配合使用？
**答**：`Roofline` 双对数图谱根据操作强度与实测 Ops/Cycle 将程序归因至算力受限、各级缓存/主存带宽受限或控制停顿受限；学生据此对比开启 `TAGE`（压降 MPKI 至 `4.60`）或 `RPT` 硬件预取（覆盖率 `97.75%`，影子缓存测得污染率 `0.38%`）前后的坐标迁移，直观理解软硬件协同调优原理。

### Q8：`SimProbe` 动态探针如何实现零客户机扰动并保证有界终止？
**答**：`SimProbeVm` 运行在模拟器宿主侧，挂载于 `OnPc`、`OnSymbol`、`OnTrap`、`OnSyscall`、`OnTlbMiss` 事件，不占用客户机指令周期、寄存器或栈内存。加载期静态校验器 `verify_bytecode` 检查指令条数上限、拒绝任何后向跳转，并通过抽象解释校验每步操作数栈深度边界，保证每次触发均在有限步内停机。

### Q9：针对无桌面环境的 openEuler 云服务器，项目提供了哪些支持？
**答**：除支持 `x86_64`、鲲鹏 `aarch64` 与 `riscv64` 的 `--offline` 离线构建、`simcore.spec` RPM 打包、多阶段安全容器及宿主机 Linux `perf` 双层剖析外，项目内置了零 `ncurses` 依赖的 **`simcore tui` ANSI 多窗格终端座舱**，支持在纯 SSH 会话中查看寄存器、反汇编、`Sv39/Sv48` 页表并执行时间旅行逆向单步。

### Q10：当前距离引导标准 Linux 内核还需要补充哪些模块？
**答**：现有底座已具备 `RV64IMAC + B + Zicond`、`M/S/U` 特权级与 `Sstc`、16 项硬件 `PMP`、`Sv39` 与 `Sv48` 多级页表、`SimSBI v1.0`、`CLINT/PLIC/UART16550A/VirtIO-Blk/VirtIO-RNG/Goldfish RTC` 以及大端序 `FDT v17 (.dtb)` 生成能力。后续主要需扩展单双精度浮点指令集（`RV64FD`）及 `initramfs` 引导加载流程。
