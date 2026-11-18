# 阶段十一过程记录：全栈九模块 CLI/HTTP/GDB 集成、八阶实验 DiffTest 锁步验证与性能基准收官

- **阶段编号**：Stage 11
- **所属项目**：SimCore — 面向操作系统教学与全栈微架构剖析的 RISC-V 多核全系统模拟器
- **参赛队伍**：复旦大学 `SimCore`（`T2026102469913154`）
- **文档许可**：CC-BY-SA 4.0（详见根目录 `LICENSE-DOCS`）

---

## 1. 阶段收官目标

在九大底层与高阶核心模块研发完备的基础上，本阶段完成了全工作空间顶层集成、统一命令行与双模调试服务器落地、全量实验端到端锁步验证及文档体系收官：

1. 建立统一的 9-Crate Cargo 工作空间（根 `Cargo.toml` 与 `.cargo/config.toml`），确保零外部第三方依赖、全仓 `#![forbid(unsafe_code)]` 且零编译/文档警告；
2. 完成 **`crates/simcore-cli`** 统一门户开发：整合 `run`、`cc`（SysC 编译）、`asm`、`disasm`、`lab`（含 `--verify-all --difftest`）、`bench`、`gdb`（含 `$bs`/`$bc` 逆向执行扩展）与 `serve`（17 个 RESTful JSON/SVG/Perfetto/Kanata 端点）；
3. 完成 **`web/`（SimCore Studio）** 旗舰级升级：新增时间旅行逆向控制栏与多核 Hart 切换器、SysC 在线 `-O0/-O1/-O2` 编译与 TAC IR 优化对比视图、流水线瀑布流与 TAGE/RPT/MESI/DiffTest 前沿微架构仪表盘、内嵌交互式 SVG 火焰图预览与标准轨迹下载；
4. 完成全套技术设计方案、八阶实验教学指导书、openEuler 24.03 LTS 深度适配手册与现场答辩演示指南。

---

## 2. 端到端集成调试纪实：中断处理开销与时钟量子调优

在首次运行跨九模块全链路端到端验证命令 `simcore lab --verify-all --difftest` 时，8 个实验中有 6 个（`lab1`、`lab3`、`lab5`、`lab6`、`lab7`、`lab8`）一次性零分叉通过，同时真实全系统周期级仿真精准暴露了 `lab2` 与 `lab4` 中硬编码过短时钟间隔导致的异步中断活锁现象：

1. **`lab2_trap_timer` 时钟中断合并问题**：
   - *根因剖析*：初始 `TIMER_INTERVAL` 设为 `32` 周期，而 S 态中断处理函数在关中断（`sstatus.SIE = 0`）期间通过轮询串口输出提示字符串需约 `510` 周期。这导致 M 态 CLINT 定时器在第一次 S 态处理尚未返回前连续触发后续两次比较匹配，两次挂起信号在 `mip.SSIP` 单比特寄存器上发生合并（Coalescing），最终仅计数 2 次便停止。
   - *解决措施*：根据串口输出真实指令周期预算，将 `TIMER_INTERVAL` 调整为合理的 `1200` 周期，3 次周期性时钟中断与 S 态 `ecall` 陷入恢复全部精确触发。
2. **`lab4_preempt_sched` 抢占时间片活锁问题**：
   - *根因剖析*：M 态时钟中继叠加 S 态 272 字节完整 `TRAPFRAME` 保存、任务控制块 `swtch` 切换及寄存器恢复共消耗约 `145` 周期，超出初始设定的 `PREEMPT_QUANTUM = 120`，导致每次 `sret` 返回用户态瞬间再次触发抢占中断，用户态有效推进指令数为 0。
   - *解决措施*：将抢占时间片调整为 `PREEMPT_QUANTUM = 600` 周期，使抢占式时钟调度与 `SYS_YIELD`/`SYS_WRITE`/`SYS_EXIT` 系统调用协同平稳运转。

修复后重新运行 `cargo run --release -p simcore-cli -- lab --verify-all --difftest`：**全部 8/8 阶实验 100% 通过，累计完成 `69,960` 次退休指令级 `DiffTest` 黄金锁步比对（零单比特偏差）**。

---

## 3. Release 实测性能与微架构基准数据摘要

基于 `simcore bench` 与 `packaging/openeuler/run_benchmarks.py` 自动化脚本采集的真实 Release 评测结果验证了各项核心设计的量化收益：

- **SoftTLB（`uITLB` + `uDTLB`）与基本块译码缓存耦合快路径加速**：在包含完整 Sv39 三级页表权限与 A/D 位维护的全系统 S 态内核负载下，耦合快路径命中率达 **`99.97%`**，实测全系统模拟吞吐率从无缓存黄金参考路径的 `22.53 MIPS` 跃升至 **`309.50 MIPS`（`13.74x` 加速比）**，且与无缓存黄金路径保持比特级一致；
- **Seznec TAGE vs Bimodal 分支预测对比**：在嵌套与相关控制流负载下，TAGE（`L = [4, 12, 32, 96]`）预测准确率达 **`97.78%`**，MPKI 低至 **`4.60`**，驱动超标量流水线 IPC 提升至 **`1.160`**；
- **SysC 编译器 `-O2` 多遍优化收益**：相比 `-O0` 基线，三地址码（TAC IR）指令数消减 **`8.8%`**，目标机器码体积缩减 **`22.8%`**，实际全系统运行周期减少 **`25.9%`**；
- **Chen & Baer RPT 硬件预取与多核 MESI 侦听**：在步长访存负载上 RPT 预取准确率达 **`98.86%`**、缺失覆盖率达 **`97.75%`**；4 核 SMP MESI 侦听一致性模型精确捕获共享行无效化与伪共享乒乓事件；
- **4KiB 脏页增量时间旅行压缩率**：相比全量 16MiB 物理内存转储，稀疏脏页快照实现 **`743.2x`** 空间压缩率（节省 **`99.87%`** 宿主内存），支持回环 TCP GDB RSP `$bs`/`$bc` 与 Web 端毫秒级逆向回退。

---

## 4. 全仓质量门禁与开源合规终检

- **编译与测试门禁**：`cargo check --workspace --all-targets`、`cargo test --workspace`、`cargo doc --workspace --no-deps` 在 `-D warnings` 严格模式下全部零警告通过（含回环 HTTP 17 端点契约测试与回环 GDB RSP 逆向调试集成测试）；
- **前端离线隔离门禁**：`node --check web/app.js` 零错误，152 处 DOM 引用全部对齐，零外部 CDN 链接；
- **隐私与许可证门禁**：全仓受控文件通过敏感信息扫描，确认零个人隐私泄露，代码（`MulanPSL-2.0 / Apache-2.0`）与文档（`CC-BY-SA 4.0`）许可证完备。
