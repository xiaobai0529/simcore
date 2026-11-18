# SimCore 华东区域赛现场演示、视频录制脚本与评委答辩指南

> **赛事名称**：2026 全国大学生计算机系统能力大赛 · 操作系统设计赛（华东区域赛）— OS应用开发赛道  
> **参赛高校**：复旦大学 ｜ **赛队名称**：`SimCore` ｜ **队伍 ID**：`T2026102469913154`  
> **建议时长**：标准演示视频 `10–12 分钟` ｜ 区域赛现场演示 + 专家问答 `15 + 10 分钟`

---

## 目录

1. [演示前环境就绪核查清单（Pre-Flight Checklist）](#1-演示前环境就绪核查清单pre-flight-checklist)
2. [12 分钟高燃全流程实机演示与视频录制脚本](#2-12-分钟高燃全流程实机演示与视频录制脚本)
3. [七大标志性高光时刻分步指令速查卡](#3-七大标志性高光时刻分步指令速查卡)
4. [十道评委高频深度技术质询与标准应答指南（Judge Q&A）](#4-十道评委高频深度技术质询与标准应答指南judge-qa)

---

## 1. 演示前环境就绪核查清单（Pre-Flight Checklist）

在开始录制参赛演示视频或进入区域赛现场答辩席前，建议用 60 秒完成以下四项准备，确保全程零卡顿、高对比度呈现：

1. **二进制预热与十阶锁步验证检查**：
   ```bash
   cargo build --workspace --release
   ./target/release/simcore lab --verify-all --difftest
   ```
   确认 `127.0.0.1:8080`（Web 工作台）与 `127.0.0.1:1234`（GDB RSP 调试端口）未被占用。
2. **双窗口分屏布局建议**：
   - **左半屏**：终端窗口（字号 `16pt–18pt`，演示 `simcore lab`、`simcore bench`、`simcore tui` 与 `gdb-multiarch`）；
   - **右半屏**：浏览器打开 `http://127.0.0.1:8080`（`SimCore Studio` 暗色工程主题）。
3. **断网自证亮点**：现场可直接关闭 Wi-Fi 或开启浏览器 DevTools `Network -> Offline`，证明 `SimCore Studio` 零外部 CDN 依赖、100% 本地闭环响应。

---

## 2. 12 分钟高燃全流程实机演示与视频录制脚本

```mermaid
flowchart LR
    M1["00:00-01:30\n痛点破题与零依赖自证"] --> M2["01:30-03:30\n十阶实验 DiffTest 全绿\n与 368 MIPS / OoO 基准"]
    M2 --> M3["03:30-05:30\nSysC -O0 vs -O3 (RVA23)\nCSE 与无分支代码透视"]
    M3 --> M4["05:30-07:15\nSv39 高半核 + Sstc\n+ Lab 10 CoW 缺页恢复"]
    M4 --> M5["07:15-09:00\n743x 压缩 Time-Travel\n+ SSH TUI 与 GDB 逆向"]
    M5 --> M6["09:00-10:45\n4-Wide OoO + TAGE/RPT\n+ 双核 SMP MESI 乒乓"]
    M6 --> M7["10:45-12:00\n双图同屏 火焰图+Roofline\n与 Konata / perf 协同"]
```

---

### 第 1 幕（`00:00 – 01:30`）：痛点破题与“零依赖 + 纯 Safe Rust”硬核自证

- **讲解要点**：
  > “各位评委老师好！我们是复旦大学 SimCore 团队。针对系统教学中‘QEMU 全系统微架构黑盒、Ripes 单核用户态无 MMU/中断、交叉编译环境配置繁重’三大痛点，我们基于 openEuler 自主研发了 **SimCore**——贯通编译技术、乱序超标量体系结构与多核操作系统的全栈白盒平台。全仓 **9 大核心 Crate 零第三方外部依赖**，且 100% 强制启用 `#![forbid(unsafe_code)]`。”
- **实机终端演示命令**：
  ```bash
  grep -rn "forbid(unsafe_code)" crates/*/src/lib.rs crates/*/src/main.rs
  ```

---

### 第 2 幕（`01:30 – 03:30`）：十阶实验 `87,939` 次 `DiffTest` 锁步验证与 `368 MIPS` 基准

- **讲解要点**：
  > “SimCore 独创耦合式 `SoftTLB (uITLB/uDTLB)` 与 **宏操作融合超循环**，并内置香山/NEMU 风格逐退休指令 `DiffTest` 黄金锁步引擎。下面我们一键运行从裸机串口、Sv39 分页、抢占微内核、VirtIO 块驱动、双核原子锁、SysC 诊断内核，直到 **Lab 9 RVA23/`Sstc` 零陷入定时器与 Lab 10 `Sv39` 按需调页/写时复制（CoW）** 的全部 **10 个实验**！”
- **实机终端演示命令**：
  ```bash
  # 1. 一键跑通 10/10 实验并签发 87,939 次提交 0 偏差的 DiffTest 锁步等价证书
  ./target/release/simcore lab --verify-all --difftest

  # 2. 运行六大子系统微架构与吞吐率量化基准评测
  ./target/release/simcore bench
  ```
- **评委视觉焦点**：
  1. `10/10 Labs PASSED`（`86,715` 周期、`87,939` 次锁步验证 `0` 偏差）；
  2. `simcore bench` 实测展示：Sv39 分页吞吐率高达 **`324.86 MIPS`（`17.30x` 加速）**、裸机高达 **`368.58 MIPS`（`16.41x` 加速）**，`4-Wide OoO` 达到 **`2.729` IPC（`3.27x` 加速）**，4KB 脏页时间旅行压缩比达 **`743.2x`**！

---

### 第 3 幕（`03:30 – 05:30`）：高光一 —— `SysC` 编译器 `-O0` vs `-O3 (RVA23)` 实时对比

- **讲解要点**：
  > “启动 `simcore serve` 打开零外部 CDN 的 **SimCore Studio**，切入 **SysC 编译器面板**。我们现场对比 `-O0` 与 **`-O3 (RVA23)`** 编译 `Lab 8` 诊断内核！”
- **实机交互动作**：
  1. 终端后台启动服务：`./target/release/simcore serve --addr 127.0.0.1:8080 &`
  2. 在浏览器 `#tabSysC` 先选 **`-O0`** 编译（`444` 条 TAC IR，`5,372 B`），再切至 **`-O3 (RVA23)`** 点击 **`⚙ 编译 SysC 并加载`**：并排展示局部 `CSE` 将 TAC IR 压降至 **`372` 条（`-16.2%`）**，后端自动生成 **`Zba` (`sh2add/sh3add`)** 变址寻址与 **`Zicond` (`czero.eqz/nez`)** 无分支选择序列，代码段缩减 **`26.9%`**、运行周期缩短 **`26.5%`**！

---

### 第 4 幕（`05:30 – 07:15`）：高光二 —— `Sv39` 高半核、`Sstc` 零陷入与 `Lab 10 CoW` 缺页分裂

- **讲解要点**：
  > “在操作系统虚存与特权演进教学上，我们演示 **Lab 3 高半核跳转**、**Lab 9 `Sstc` 零 M 态陷入时钟** 与压轴 **Lab 10 按需调页 + 写时复制（CoW）**。”
- **实机交互动作**：
  1. 加载 **`Lab 3`** 运行：右侧 **Sv39 页表内省面板** 无副作用合并展示 `0x8000_0000` 恒等映射与 `0xFFFF_FFC0_8000_0000` 高半核别名，位域拆解器实时解析 `VPN[2]=258`；
  2. 加载 **`Lab 10 (Sv39 CoW)`** 运行：展示 U 态先触发 `LoadPageFault (13)` 动态分配零页，随后写共享只读页触发 `StorePageFault (15)` 拷贝私有 4KiB 物理页并升级 `PTE_W`，原父物理页完好无损！

---

### 第 5 幕（`07:15 – 09:00`）：高光三 —— `Time-Travel` (`⏪`)、openEuler `simcore tui` 与 GDB 逆向

- **讲解要点**：
  > “依托 **743.2 倍压缩比** 的 4KB 稀疏脏页快照，SimCore 支持浏览器、纯 SSH 终端 `TUI` 与 `GDB` 三端时间旅行逆向排障！”
- **实机交互动作**：
  1. 在浏览器 `Lab 10` 中点击 **`⏪ 回退至上次Trap`**，瞬间精准回到 `StorePageFault` 触发前一条 `sd` 指令，对比页表分裂前后的物理帧号；
  2. 切回左半屏终端，现场运行无头 SSH 多窗格终端座舱：
     ```bash
     ./target/release/simcore tui lab9_rva23_sstc --cmds "s 5; b 2; ooo; pt; q"
     ```
     展示无需浏览器的五窗格 ANSI 界面、逆向倒退 `b 2` 与乱序执行时间轴！

---

### 第 6 幕（`09:00 – 10:45`）：高光四 —— `4-Wide OoO`、`TAGE`/`RPT` 与双核 `SMP MESI` 剖析

- **实机交互动作**：
  1. 加载 **`Lab 6`（双核 SMP 原子自旋锁）** 运行：切换顶部 `Hart 0 / Hart 1`，在 **`#tabMicroarch`** 展示双核争用 `amoswap.w.aq/rl` 锁引发的 `934` 次 `BusRdX` 与 `1,123` 次 `MESI` 64B 乒乓事件；
  2. 查看 **3-Way 微架构对决卡片**：对比 5 级顺序（`0.835` IPC）、双发射（`1.057` IPC）与 **`4-Wide OoO`（`2.729` IPC，`3.27x` 加速，消除 `7,791` 次 `WAR/WAW` 假相关、命中 `2,380` 次 `LSQ STLF` 转发）**，以及 Seznec `TAGE` `4.60` MPKI 与 Chen & Baer `RPT` `0.38%` 极低缓存污染率。

---

### 第 7 幕（`10:45 – 12:00`）：高光五 —— 双图同屏 `SVG 火焰图 + Berkeley Roofline` 与总结

- **实机交互动作**：
  1. 切换至 **`火焰图与轨迹导出 (#tabFlamegraph)`** 选择 **`双图同屏`**：左侧悬停查看内核符号 **SVG 火焰图**，右侧同步呈现 **Berkeley 双对数 L1/L2/DRAM 三级带宽屋顶 `Roofline` `<svg>` 图谱** 与自动瓶颈归因；
  2. 一键下载 `.svg`、Perfetto `.json` 与 Konata `Kanata\t0004` 轨迹，结合 openEuler RPM/容器与 `perf stat` 双层剖析总结收尾！

---

## 3. 七大标志性高光时刻分步指令速查卡

| 演示看点 | 现场一键复现命令 |
| :--- | :--- |
| **1. 十阶实验 + DiffTest 锁步全绿** | `./target/release/simcore lab --verify-all --difftest` |
| **2. 六大微架构与 368 MIPS 基准评测** | `./target/release/simcore bench --markdown bench_live.md` |
| **3. SysC `-O3 (RVA23)` 编译 IR 对比** | `./target/release/simcore cc labs/lab8_sysc_shell/kernel.sc -O3 -o lab8.elf --emit-ir --emit-asm` |
| **4. 启动全栈可视化工作台 (`Lab 10 CoW`)** | `./target/release/simcore serve --addr 127.0.0.1:8080 --lab lab10_cow_demand_paging` |
| **5. openEuler 纯 SSH 多窗格终端座舱** | `./target/release/simcore tui lab9_rva23_sstc --cmds "s 5; b 2; ooo; pt; q"` |
| **6. 4-Wide OoO 运行并导出四类轨迹** | `./target/release/simcore run labs/lab7_branch_locality/kernel.S --pipeline ooo --flamegraph f.svg --roofline r.svg --perfetto p.json --kanata k.kanata` |
| **7. GDB RSP 正向与时间旅行逆向调试** | `./target/release/simcore gdb lab4_preempt_sched --port 1234` |

---

## 4. 十道评委高频深度技术质询与标准应答指南（Judge Q&A）

### Q1：相比已经非常成熟的 QEMU 和教学界常用的 Ripes，SimCore 的核心差异化价值是什么？
**答**：QEMU 与 Ripes 分别处于“全系统黑盒虚拟化”与“单核用户态图形步进”两个极端：QEMU 没有乱序 ROB/LSQ、没有 TAGE/RPT/MESI/Roofline 微架构状态，且页表分裂过程对学生不可见；Ripes 则没有 M/S/U 特权级、没有 Sv39 MMU 与 CoW 缺页异常、也不支持多核 SMP。**SimCore 贯通了完整象限**——既以 **`324.86–368.58 MIPS`** 高速运行十阶多核/CoW/RVA23 内核实验，又白盒暴露了 `SysC -O3` 编译 IR、4 发射乱序流水线、多核 MESI 伪共享与 4KB 脏页时间旅行逆向调试。

### Q2：在 100% 纯 Safe Rust（`#![forbid(unsafe_code)]`）且无 JIT 的前提下，你们是如何把 Sv39 全系统吞吐率做到 `324.86 MIPS`（`17.30x` 加速）的？
**答**：传统解释器慢在两点：一是每条取指/访存都要在物理 DRAM 中走三层 Sv39 页表遍历，二是逐条分发循环分支开销大。我们在 `simcore-core` 中实现了 **耦合式每核 `SoftTLB (uITLB/uDTLB)` + 宏操作融合超循环（Macro-Op Fused Superloop）**：仅当硬件 PTW 完成权限、PMP 与原子 `A/D` 位更新后才填入快表；基本块构建阶段将相邻惯用指令对（如 `lui+addi`、`auipc+addi`、`slli+add`、`addi+bnez`）静态融合为 `FusedOp`，超循环在单次迭代内无分支执行完整基本块，并同步精确批处理时钟与缓存计数，实现了 `17.30x` 实测加速。

### Q3：引入如此激进的 `SoftTLB`、宏操作融合与 `DecodeCache` 后，如何证明没有破坏任何特权级、PMP 或 CoW 缺页语义？
**答**：通过硬件级精确失效不变量与 **`DiffTest` 形式化锁步验证**双重保障：任何 `sfence.vma`、`fence.i`、`satp/mstatus/sstatus/pmp*` 写入、特权级跳变以及命中代码页桶的物理写均会立即触发对应快表与纪元失效；更重要的是，`--difftest` 模式将快路径机器与完全禁用缓存的黄金三级 PTW 解释器置于逐提交锁步比对之下，十阶实验（含动态改写叶 PTE 的 `Lab 10 CoW`）共 **`87,939` 次状态帧比对实现 `0` 比特偏差**！

### Q4：4 发射乱序超标量引擎（`OooCoreSim`）建模了哪些关键硬件机制？为什么在 `Lab 8` 上能取得 `3.27x` 于五级流水线的加速？
**答**：顺序流水线受困于队头阻塞与寄存器名假相关。`OooCoreSim` 完整建模了 **96 项物理寄存器重命名（PRF + RAT）**、**64 项顺序提交 ROB**、**32 项动态唤醒发射队列（IQ）** 与 **16 项加载存储队列（LSQ）**。在 `Lab 8` 上，寄存器重命名直接消除了 **`7,791` 次 `WAR/WAW` 假相关**，而 LSQ 动态地址消歧实现了 **`2,380` 次存储到加载 1 周期旁路转发（STLF Hits）**，将有效 IPC 从 `0.835` 大幅推升至 **`2.729`（`3.27x`）**。

### Q5：自研 `SysC` 编译器的 `-O3 (RVA23)` 相比 `-O2` 做了哪些关键改进？如何保证无分支转换与窥孔优化的绝对安全性？
**答**：`-O3` 新增了基本块局部公共子表达式消除（`pass_local_cse`）与面向 RVA23 的指令选择：将指针缩放 `base + (idx << 1/2/3)` 直接合成单条 `Zba` `sh1add/sh2add/sh3add` 指令；对无内存解引用与除零风险的纯值三元选择执行安全 `If-Conversion`，生成无分支 `Zicond`（`czero.eqz + czero.nez + or`）序列消除误预测惩罚；同时窥孔优化器内置 `t6` 暂存器前向活性扫描，且对 `mmio_*`/`csr_*` 施加硬件副作用屏障，确保 `-O0 == -O1 == -O2 == -O3` 锁步运行结果完全一致。

### Q6：时间旅行逆向调试是如何做到 `743.2x` 内存压缩比的？倒退一步需要多长时间？
**答**：我们采用 **4KiB 稀疏脏页写时差分检查点 + 精确步数前向确定性重放**。在 `16 MiB` DRAM 的 `Lab 4` 多任务内核中采集 58 个检查点，全量拷贝需 `928 MiB`，而稀疏脏页仅记录被修改的栈页与内核数据页，总计仅占 **`1.25 MiB`（`743.2x` 压缩，节省 `99.87%` 内存）**。回退时恢复最近检查点并重放百余条指令，结合超循环引擎耗时低于 **0.1 毫秒**。

### Q7：Berkeley `Roofline` 模型与 Seznec `TAGE`、Chen & Baer `RPT` 在教学中如何形成联动闭环？
**答**：`Roofline` 双对数图谱给出宏观瓶颈定性（例如将 `Lab 7` 定位为 `ControlStallBound` 或 `MemoryBoundDRAM`），学生随即启用 `TAGE`（压降 MPKI 至 `4.60`）或开启 `RPT` 步长预取（达到 `97.75%` 覆盖率且影子缓存核验污染率仅 `0.38%`），再次观察负载点在 `Roofline` 图上垂直向上逼近算力屋顶，形成“发现瓶颈 -> 施加微架构/编译优化 -> 定量验证收益”的科研级闭环。

### Q8：`SimProbe` 动态探针如何实现客户机“零扰动”并防止外部恶意字节码死循环？
**答**：`SimProbeVm` 完全运行在宿主侧，通过 `OnPc`、`OnSymbol`、`OnTrap`、`OnSyscall`、`OnTlbMiss` 旁路采集上下文，消耗 **0 个客户机周期与 0 字节客户机内存**。加载期静态校验器 `verify_bytecode` 强制无后向跳转（DAG 控制流数学保证最多 $|P|$ 步停机）并静态推导每条指令的操作数栈深度上下界，彻底杜绝栈溢出与死循环。

### Q9：针对没有图形界面的 openEuler 远程服务器，`simcore tui` 和整个适配工程提供了怎样的体验？
**答**：我们不仅提供离线 `--offline` 编译、标准 `simcore.spec` RPM 包、`openeuler:24.03-lts` 安全容器与宿主机 Linux `perf` 双层剖析，还专门打造了零 `ncurses` 依赖的 **`simcore tui` ANSI 多窗格终端座舱**。学生仅凭校园网纯 SSH 登录即可在一个终端窗口内同时查看寄存器、反汇编、Sv39 页表、UART 输出与 4-Wide OoO 时间轴，并直接敲击 `b` 或 `trap` 进行时间旅行逆向调试。

### Q10：后续若向引导完整 Linux / openEuler RISC-V 内核演进，当前架构已具备哪些基础？
**答**：当前硬件底座已高度齐备：包含 `RV64IMAC` + RVA23 `Zba/Zbb/Zicond`、`M/S/U` 特权级与 `Sstc` 直通定时器、16 项硬件 `PMP`、`Sv39`（1GiB/2MiB/4KiB 页与原子 A/D）、`SimSBI v1.0` 全扩展、`CLINT`、`PLIC`、`16550A UART`、`VirtIO-Blk v2`、**`Goldfish RTC` 实时钟** 与动态大端序 `FDT v17 (.dtb)`，加之 **`324.86 MIPS`** 的分页仿真速度，后续仅需补充 `RV64FD` 浮点扩展即可平滑引导标准 Linux 镜像。
