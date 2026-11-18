# 阶段四至七过程记录：超标量流水线、时间旅行剖析与前沿微架构子系统研发

- **阶段编号**：Stage 04 – Stage 07
- **所属项目**：SimCore — 面向操作系统教学与全栈微架构剖析的 RISC-V 多核全系统模拟器
- **参赛队伍**：复旦大学 `SimCore`（`T2026102469913154`）
- **文档许可**：CC-BY-SA 4.0（详见根目录 `LICENSE-DOCS`）

---

## 1. 阶段演进背景与设计目标

在完成底层指令集（`simcore-isa`）、QEMU-`virt` 外设总线（`simcore-hw`）与离线可视化原型（`web/`）后，为进一步提升 SimCore 在**计算机体系结构深度**、**内核排障生产力**与**非侵入式科研级可观测性**上的核心竞争力，团队并行推进并完成了三大高阶子系统与配套学术研究报告的研发验证：

1. **`crates/simcore-pipeline`**：周期精确 5 级顺序 / 双发射超标量流水线时序模型、经典五类分支预测器与多核 SMP MESI 缓存一致性仿真器；
2. **`crates/simcore-trace`**：4KiB 脏页写时差分时间旅行逆向调试引擎、纯 Rust 交互式 SVG 火焰图渲染器、Chrome/Perfetto 多轨时序导出器与硬件故障注入框架；
3. **`crates/simcore-frontier` + `docs/frontier-research.md`**：融合国际体系结构经典论文与开源芯片验证方法学的前沿子系统——涵盖 **Seznec TAGE 分支预测器**、**Chen & Baer RPT 硬件步长预取器**、**香山/NEMU 风格 `DiffTest` 锁步验证引擎**、**类 eBPF 安全字节码动态探针虚拟机 `SimProbe`** 以及 **`Kanata v0004`（Konata）标准流水线轨迹导出器**。

三个 Crate 均严格保持 **`#![forbid(unsafe_code)]`** 与 **100% 零第三方外部依赖**。

---

## 2. 超标量流水线与多核 MESI 仿真（`simcore-pipeline`）

### 2.1 顺序五级与双发射超标量统一时序模型

为避免时序统计代码与功能执行引擎紧耦合，`pipeline.rs` 定义了轻量化退休指令轨迹结构 `TraceInstr { pc, len, rd, rs1, rs2, class: OpClass, extra_mem_stall }`，通过可配置参数 `PipelineConfig` 同时驱动两类微架构形态：

- **经典单发射五级流水线（`issue_width = 1`）**：精确建模 `IF -> ID -> EX -> MEM -> WB` 各级推进。当开启数据旁路（`enable_forwarding = true`）时，普通算术写后读（RAW）零周期停顿，仅 `Load -> 紧邻依赖指令` 产生 1 周期 Load-Use 停顿；当关闭旁路时，完整复现等待 `WB` 写回的 1–2 周期数据冒险停顿，直观支撑体系结构课堂对比实验。
- **双发射超标量流水线（`issue_width = 2`）**：在同一周期内对满足寄存器非依赖、非连续控制转移且无访存端口冲突的相邻指令对执行并行发射配对（Dual-Issue Pairing），同时建模多周期乘除法结构/写回等待与分支误预测冲刷惩罚，并通过 64 项有界历史缓冲输出 ASCII 指令流水线时空瀑布图（`render_ascii_waterfall`）。

### 2.2 硬件分支预测套件与多核 SMP MESI 伪共享检测

- **分支预测层次（`branch.rs`）**：完整实现 `AlwaysNotTaken`、`Btfnt`（后向跳转预测发生，前向预测不发生）、`Bimodal`（2-bit 饱和计数器表）、`GShare`（全局分支历史异或 PC）与 `Tournament`（局部历史预测器 + 全局历史预测器 + 选择元预测器），并集成直接映射/组相联 **BTB** 与 **16 项返回地址栈（RAS）** 以消除函数调用返回（`call`/`ret`）的目标地址误预测。
- **多核侦听一致性与伪共享分析（`mesi.rs`）**：针对 `1..=8` 个 SMP 核心各自的私有 64B 缓存行 L1 数据缓存，完整实现 MESI 四态（`Modified` / `Exclusive` / `Shared` / `Invalid`）在侦听总线事务（`BusRd`、`BusRdX`、`BusUpgr`、Cache-to-Cache Intervention）下的跃迁，并追踪每个缓存行最近一次写入的核心号与行内字节偏移——当不同核心交替写入同一 64B 缓存行的**不同字节偏移**导致反复无效化时，精确累计 `ping_pong_events`（伪共享检测），为多核自旋锁与每核数据结构对齐调优提供量化依据。

---

## 3. 增量时间旅行调试、火焰图与故障注入（`simcore-trace`）

### 3.1 基于 4KiB 脏页差分的 O(1) 检查点与确定性重放

若在逆向调试中每隔数千条指令全量拷贝一次 16MiB 物理内存，仅百余个检查点便会耗尽数 GB 宿主机内存。`timetravel.rs` 采用了高效的**基线页哈希 + 4KiB 脏页差分快照（Dirty-Page Snapshot）**机制：
- 初始化时计算基线物理内存各 4KiB 页帧指纹，生成快照 `MachineSnapshot` 时仅保存相对基线发生过改写的 `(page_index, Vec<u8>)` 脏页及精简寄存器/外设状态块，实测内核实验负载快照体积压缩率达数十倍；
- 调用逆向回退（如 `step_back(n)` 或 `reverse_to_last_trap()`）时，`TimeTravelLog::plan_rewind(target_instret)` 二分查找小于等于目标指令数的最近快照索引 `snapshot_index` 及精确前向重放步数 `forward_steps`，先以 O(1) 复杂度原地恢复脏页与核状态，再确定性快进 `forward_steps` 步，精确停靠在崩溃发生前一拍。

### 3.2 原生交互式 SVG 火焰图、Perfetto 多轨导出与硬件故障注入

- **零依赖可视化火焰图（`profiler.rs`）**：`ExecutionProfiler` 根据每核 `is_call`/`is_ret` 与 Trap 进入/退出事件维护影子调用栈（Shadow Call Stack），结合 `SymbolTable` 将地址实时映射为内核符号名。`render_flamegraph_svg` 直接拼接标准独立 `<svg>` 文档，按包含周期（Inclusive Cycles）比例计算水平宽度与暖色渐变色值，并内嵌 `<title>` 悬停详情提示。同时 `export_chrome_trace_json` 严格遵循 JSON 字符串转义规范输出兼容 `ui.perfetto.dev` 的多核调用跨度轨与 IPC/TLB 计数轨。
- **确定性硬件故障注入（`fault.rs`）**：`FaultInjector` 支持单次与周期性故障规则调度，涵盖物理内存位翻转（`FlipDramBit`）、虚假外部中断注入（`InjectSpuriousIrq`）、VirtIO 磁盘扇区静默字节损坏（`CorruptVirtioSector`）、强制 TLB 冲刷与总线周期延迟，并记录完整故障触发与系统恢复审计日志。

---

## 4. 前沿微架构与非侵入式观测引擎（`simcore-frontier`）

为对标国际前沿模拟器与开源芯片验证生态，团队撰写了专题研究报告 `docs/frontier-research.md`，并在 `crates/simcore-frontier` 中工程化落地了五项核心组件：

```mermaid
flowchart LR
    TRACE_IN["退休指令与访存流"] --> TAGE["Seznec TAGE 预测器\nL=[4, 12, 32, 96] + Bimodal 对照"]
    TRACE_IN --> RPT["Chen & Baer RPT 预取器\n四状态机 + 覆盖率/污染率量化"]
    TRACE_IN --> DIFF["XiangShan/NEMU DiffTest\n逐指令 ArchStateFrame 锁步验证"]
    TRACE_IN --> PROBE["SimProbe 探针虚拟机\n静态校验字节码 + 直方图聚合"]
    TRACE_IN --> KANATA["Kanata v0004 导出器\n直连 Konata 超标量流水线查看器"]
```

1. **Seznec TAGE 几何历史分支预测器（`tage.rs`）**：由无标签 Bimodal 基础表 `T0` 与历史长度呈几何级数增长的 4 个标记组件表 `T1..T4`（`L = [4, 12, 32, 96]`）组成。通过循环移位折叠历史寄存器（`FoldedHistory`）在每次分支更新时以 O(1) 位运算维护长全局历史的索引折叠值与双折叠防别名标签；完整实现最长匹配 `Provider`、次长备选 `AltPred`、3-bit 有符号饱和预测计数器及 2-bit `u` 有用位周期老化机制，并内置与同面积 Bimodal 的实时准确率及 **MPKI** 对比引擎。
2. **Chen & Baer 引用预测表（RPT）步长预取器（`prefetcher.rs`）**：以访存指令 `PC` 索引维护 `Init`、`Transient`、`Steady`、`NoPred` 四状态有限自动机，检测稳定等差访存步长（`stride = addr - prev_addr`）并发起可配置预取度（Degree）的前瞻缓存行预取，同时区分有用预取、冗余预取与未命中驱逐造成的**缓存污染率（Pollution Rate）**。
3. **香山 / NEMU 风格 `DiffTest` 锁步验证引擎（`difftest.rs`）**：针对模拟器引入 Decode Cache 与快路径后的正确性保障需求，在每条指令提交边界逐字段比对被测端（DUT）与黄金参考端（REF）的 `ArchStateFrame`（含 `pc`、`priv_mode`、`x0..x31` 及核心 M/S 特权 CSR）。一旦发现单比特不一致，立即冻结现场并结合最近提交指令环形缓冲区输出精确到首个分叉 `instret` 的寄存器差分诊断报告；全程一致则签发 `EquivalenceCertificate` 等价性证书。
4. **类 eBPF 安全字节码内核探针虚拟机（`simprobe.rs`）**：允许开发者在完全不修改、不重编译客户机 OS 镜像的前提下，将紧凑探针字节码挂载至 `OnPc`、`OnSymbol`、`OnTrap`、`OnSyscall` 或 `OnTlbMiss` 事件点。挂载前通过 `verify_bytecode` 强制执行静态安全验证（禁止后向跳转以确保有界指令数终止、静态推导每条路径操作数栈深度防止下溢/上溢），在宿主侧零侵入更新 `CounterMap` 与 64 桶 `Log2LatencyHistogram`。
5. **`Kanata v0004` 标准流水线轨迹导出与解析器（`kanata.rs`）**：严格按照开源超标量流水线可视化器 **Konata** 的 `Kanata\t0004` 文本协议规范输出周期推进（`C\t`）、指令分配（`I\t`）、标签反汇编文本（`L\t`）、阶段进出（`S\t` / `E\t`）、寄存器唤醒依赖边（`W\t`）及分支冲刷退休状态（`R\t`），并提供双向解析校验函数 `parse_kanata_v0004` 确保导出格式 100% 标准兼容。

---

## 5. 阶段验证汇总

| 子系统模块 | 测试命令与编译门禁 (`-D warnings`) | 测试通过数 |
| :--- | :--- | :--- |
| `crates/simcore-pipeline` | `cargo test` + `cargo doc --no-deps`（0 警告，0 外部依赖） | **29 / 29 通过** |
| `crates/simcore-trace` | `cargo test` + `cargo doc --no-deps`（0 警告，0 外部依赖） | **26 / 26 通过** |
| `crates/simcore-frontier` | `cargo test` + `cargo doc --no-deps`（0 警告，0 外部依赖） | **30 / 30 通过** |
