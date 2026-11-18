# 开发记录三：乱序超标量流水线、4KB 脏页时间旅行与前沿微架构剖析模块

- **所属项目**：SimCore — 面向操作系统教学与全栈微架构剖析的 RISC-V 多核全系统模拟器
- **参赛队伍**：复旦大学 `SimCore`（`T2026102469913154`）
- **文档许可**：CC-BY-SA 4.0（详见根目录 `LICENSE-DOCS`）

---

## 1. 顺序、超标量与乱序三级时序仿真（`simcore-pipeline`）

为了在不拖慢主模拟器功能执行速度的前提下提供周期级微架构观测，我们采用解耦的退休指令轨迹 `TraceInstr` 驱动三类处理器微架构模型同台对比：

1. **5 级顺序流水线与 2 发射超标量流水线（`pipeline.rs`）**：建模写后读（RAW）数据相关、开启转发后的单周期 Load-Use 停顿、多周期乘除法延迟、双发射配对规则与分支冲刷惩罚，支持导出最近退休指令的 ASCII 阶段瀑布图。
2. **4 发射乱序执行核心（`ooo.rs`）**：引入 96 个物理寄存器的重命名映射表（`RAT/PRF`）消除反相关（WAR）与输出相关（WAW），配合 64 项重排序缓冲（`ROB`）保证按序退休，并在 16 项加载存储队列（`LSQ`）中支持命中在途年长 Store 同地址时的 **1 周期存储到加载转发（Store-to-Load Forwarding, STLF）**。
3. **多核 SMP MESI 侦听一致性（`mesi.rs`）**：模拟 `1..8` 核私有 64B 缓存行在侦听总线上的 `BusRd`/`BusRdX`/`BusUpgr`/Intervention 跃迁，并通过记录行内最近写入核与字节偏移，自动统计多核写同一缓存行不同字段引发的**伪共享乒乓次数（`ping_pong_events`）**。

---

## 2. 稀疏脏页时间旅行调试与火焰图导出（`simcore-trace`）

### 2.1 4KiB 脏页差分快照与 O(1) 检查点回退

如果在逆向调试时周期性全量拷贝 16MiB 物理内存，几十个快照就会占用数百 MB 内存。`timetravel.rs` 采用基线页指纹对比策略，每次快照仅记录相对初始镜像发生过修改的 4KiB 物理页帧 `(page_idx, 4096B)` 及精简核/外设状态。在 `Lab 4` 抢占式多任务负载上，58 个检查点仅占 `1.28 MiB`（相比全量拷贝实现 **`743.2x` 压缩率**）。执行 `step_back(n)` 或 `reverse_to_last_trap()` 时，通过二分查找最近检查点恢复后再确定性前向快进剩余步数，实现毫秒级精确回退。

### 2.2 零依赖 SVG 火焰图、Perfetto JSON 与硬件故障注入

- `ExecutionProfiler` 跟踪每核影子调用栈与异常陷入跨度，直接生成独立交互式 `<svg>` 火焰图与兼容 `ui.perfetto.dev` 的 `trace_event` JSON 文件；
- `FaultInjector` 支持按退休指令数注入物理内存单比特翻转、磁盘扇区字节损坏、虚假外部中断与强制 TLB 冲洗，用于测试内核异常处理与校验和恢复逻辑。

---

## 3. 前沿预测、预取、Roofline 与非侵入式验证（`simcore-frontier`）

结合体系结构经典文献与开源芯片验证实践（详见 `docs/frontier-research.md`），我们在 `simcore-frontier` 中落地了五项剖析与验证组件：

```mermaid
flowchart LR
    STREAM["退休指令与访存地址流"] --> TAGE["Seznec TAGE 预测器\nL=[4, 12, 32, 96] 折叠历史"]
    STREAM --> RPT["Chen & Baer RPT 预取器\n四状态机与缓存污染统计"]
    STREAM --> ROOF["Berkeley Roofline 分析器\n三级带宽斜屋顶双对数 SVG"]
    STREAM --> DIFF["DiffTest 锁步比对引擎\n逐指令比对 ArchStateFrame"]
    STREAM --> PROBE["SimProbe 安全探针虚拟机\n静态校验字节码与延迟直方图"]
```

- **Seznec TAGE 分支预测器**：以基础 Bimodal 表叠加 `L = [4, 12, 32, 96]` 四组几何历史标记表，通过循环移位折叠寄存器增量维护长全局历史哈希，支持与 Bimodal 实时对比 MPKI。
- **Chen & Baer 四状态 RPT 步长预取器**：结合影子纯按需缓存（Shadow Cache）区分有用预取、冗余预取与驱逐热数据造成的缓存污染率。
- **Berkeley 分层 Roofline `<svg>` 模型**：在双对数坐标系下计算 L1/L2/DRAM 带宽斜屋顶与算力水平屋顶的交汇脊点，自动归类负载瓶颈。
- **香山/NEMU 风格 `DiffTest` 与类 eBPF `SimProbe`**：`DiffTestEngine` 在每条指令提交边界比对快路径与参考模型的全部 GPR/关键 CSR，一旦出现单比特分叉立即定位首条失配指令；`SimProbe` 通过加载期静态无后向跳转与栈深度校验保证探针有界停机，零客户机侵入采集 `CounterMap` 与 64 桶对数延迟直方图；另配 `Kanata v0004` 导出器直连开源 **Konata** 流水线查看器。
