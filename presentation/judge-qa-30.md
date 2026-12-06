# SimCore 华东区域赛评委专家 30 道深度技术质询应答卡（Judge Q&A 30 Cards）

> **赛事名称**：2026 全国大学生计算机系统能力大赛 · 操作系统设计赛（华东区域赛）— OS应用开发赛道  
> **参赛高校**：复旦大学 ｜ **赛队名称**：`SimCore` ｜ **队伍编号**：`T2026102469913154`  
> **开源合规**：源代码遵循 `MulanPSL-2.0 / Apache-2.0`（见 `LICENSE`），文档遵循 `CC-BY-SA 4.0`（见 `LICENSE-DOCS`）  
> **使用说明**：本手册面向现场答辩专家质询环节，按 **6 大技术域 × 5 道底层实现追问 = 30 张应答卡** 组织。每张卡片按 **「核心应答结论 → 源码实现与边界取舍 → 实测指标与复现命令」** 三段式编排，所有表述均对应仓库真实模块与实测数据。

---

## 全景速查索引（6 大技术域 · 30 题导航）

| 类别 | 编号 | 核心质询焦点 | 对应 Crate 与源码文件 | 关键量化指标 / 验证锚点 |
| :--- | :---: | :--- | :--- | :--- |
| **一、RISC-V 特权架构与 Sv39 / PMP / Sstc 细节** | **Q01** | Sv39/Sv48 规范地址、未对齐大页、`SUM/MXR/MPRV` 与原子 `A/D` 位 | `simcore-core/src/mmu.rs` | 三级/四级 PTW + 大页对齐校验 |
| | **Q02** | 16 项硬件 PMP 四模式、跨边界截断、`L` 锁定位与隐式 PTW 检查 | `simcore-hw/src/pmp.rs` | `u128` 区间 + `0..16` 静态优先级 |
| | **Q03** | RVA23 `Sstc` 监管态直通定时器与零 M 态陷入硬件闭环 | `simcore-core/src/csr_file.rs` | `Lab 9` 3 次时钟中断、`0` 次 M-Trap |
| | **Q04** | 三级特权中断仲裁、`WFI` 唤醒条件与 `SimSBI v1.0` 共存边界 | `simcore-core/src/{hart,sbi}.rs` | 8 类 SBI 扩展族、零 ROM 占用 |
| | **Q05** | RVC 16 位归一化、跨 4KB 页两段式取指异常与无副作用页表重构 | `simcore-isa/src/decode.rs`、`mmu.rs` | 精确 `pc+2` `stval`、零 `A/D` 污染 |
| **二、SoftTLB 与宏操作融合超循环一致性保障** | **Q06** | 纯 Safe Rust 无 JIT 达成 Linux `159.30–167.49 MIPS` 的设计原理与取舍 | `simcore-core/src/{exec,machine}.rs` | Linux Sv39 `159.30 MIPS` (`22.51x`) / 裸机 `167.49 MIPS` (`18.75x`) |
| | **Q07** | 4 类宏操作融合（`FusedOp`）寄存器别名防护与精确 PC/周期还原 | `simcore-core/src/decode_cache.rs` | Sv39 动态执行 `480,108` 对融合指令 |
| | **Q08** | 读写分离 `uDTLB` 对 `PTE.D`/CoW 的保护及亚页级 PMP 退避准则 | `simcore-core/src/{hart,mmu}.rs` | `pmp_allows_full_4k_page` 边界检查 |
| | **Q09** | 自修改代码（SMC）、动态改页表与多核 SMP `DecodeCache` 双纪元协议 | `simcore-core/src/decode_cache.rs` | `2048` 槽 + `1024` 页桶 $O(1)$ 失效 |
| | **Q10** | 超循环快路径下硬件缓存/TLB 计数器的驻留代次（Generation）统计 | `simcore-hw/src/cache.rs`、`decode_cache.rs` | 缓存计数与单步路径保持一致 |
| **三、四发射乱序 ROB/PRF/LSQ STLF 与 TAGE/RPT/MESI 微架构** | **Q11** | `4-Wide OoO` 物理寄存器重命名（`RAT+PRF=96`）与按序回收机制 | `simcore-pipeline/src/ooo.rs` | `2.721` IPC (`3.26x`)、消除 `7,720` 次假相关 |
| | **Q12** | `LSQ=16` 动态地址消歧、原子指令屏障与 1 周期 `STLF` 转发 | `simcore-pipeline/src/ooo.rs` | 命中 `2,362` 次 `STLF`、乱序发射 `8,381` 条 |
| | **Q13** | Seznec `TAGE` 几何历史 `[4,12,32,96]` 循环折叠哈希与 `altpred` 仲裁 | `simcore-frontier/src/tage.rs` | `97.78%` 准确率、`4.60` MPKI (`-97.3%`) |
| | **Q14** | Chen & Baer 四状态 `RPT` 步长预取与影子缓存污染率量化方法 | `simcore-frontier/src/prefetcher.rs` | `98.86%` 准确率、`97.75%` 覆盖、`0.38%` 污染 |
| | **Q15** | 多核 `SMP MESI` 64B 伪共享识别与双对数 `Berkeley Roofline` 归因 | `mesi.rs`、`roofline.rs`、`kanata.rs` | `BusRdX=934`、`1,123` 次乒乓、三级屋顶 SVG |
| **四、SysC 多遍优化编译器与 Zba/Zbb/Zicond 代码生成** | **Q16** | `SysC` 自然对齐结构体、指针缩放、副作用屏障与子集范围边界 | `simcore-compiler/src/{sema,ir}.rs` | 免外部交叉 GCC 编译裸机/OS 内核 |
| | **Q17** | 24 轮不动点支配常量/偏移传播与 `-O3` 局部 `CSE` 值编号算法 | `simcore-compiler/src/opt.rs` | TAC IR `-18.6%`、`.text` `-29.0%`、周期 `-27.5%` |
| | **Q18** | `-O3` RVA23 `Zicond` 安全无分支转换（防范空指针与除零投机陷阱） | `simcore-compiler/src/{opt,codegen}.rs` | `czero.eqz + czero.nez + or` 纯值守卫 |
| | **Q19** | `-O3` RVA23 `Zba` 变址融合与完整 `B (Zba+Zbb+Zbs)` 位操作内建原语 | `simcore-compiler/src/{opt,codegen}.rs` | 严格对应 `rd = rs2 + (rs1 << N)` |
| | **Q20** | 大栈帧（`>=2048B`）`t6` 前向活性窥孔校验与双向 `ELF64` 符号解析 | `codegen.rs`、`simcore-asm/src/{assembler,elf}.rs` | `-O0 == -O1 == -O2 == -O3` 锁步一致 |
| **五、4KB 稀疏脏页 Time-Travel、DiffTest 与 SimProbe 静态验证** | **Q21** | `743.2x` 压缩比 4KB 稀疏脏页检查点与防未来脏页残留的重放机制 | `simcore-trace/src/timetravel.rs` | `928 MiB -> 1.25 MiB`（节省 `99.87%`） |
| | **Q22** | Studio、SSH `TUI` 与 `GDB RSP`（`$bs/$bc`）三端无副作用逆向调试协同 | `simcore-cli/src/{gdb,session}.rs` | `peek_bytes` 避免外设读清除副作用 |
| | **Q23** | 香山/NEMU 风格 `DiffTest` 逐提交锁步比对粒度与按位异或诊断报告 | `simcore-frontier/src/difftest.rs` | 11 阶实验 `91,570` 次提交 `0` 偏差 |
| | **Q24** | 类 eBPF 动态探针 `SimProbeVm` 有界停机证明与操作数栈深度静态推导 | `simcore-frontier/src/simprobe.rs` | 零客户机周期扰动、最坏 $\le 64$ 步终止 |
| | **Q25** | 异常嵌套感知影子调用栈 `SVG 火焰图`、Perfetto 与确定性故障注入 | `simcore-trace/src/{profiler,fault}.rs` | 零 Perl/Python 依赖、5 类硬件故障注入 |
| **六、操作系统教学落地与 openEuler 生态适配** | **Q26** | `Lab 10` 按需调页 + `fork` CoW 缺页分裂实现与常见内核缺陷定位 | `labs/lab10_cow_demand_paging` | `LoadPF(13)` + `StorePF(15)` 闭环恢复 |
| | **Q27** | 10+ 阶实验与 SimOS 三课贯通设计及 `SimProbe` 过程性防作弊判分 | `simcore-cli/src/labs.rs`、`teaching-guide.md` | 四层防伪自动校验，毫秒级回归 |
| | **Q28** | 面向无桌面 openEuler 云主机的零 `ncurses` 依赖 `simcore tui` 终端座舱 | `simcore-cli/src/tui.rs` | 纯 SSH 五窗格交互、常驻内存 `< 15 MiB` |
| | **Q29** | openEuler 24.03 LTS 全架构离线构建、RPM 规范与宿主 `perf` 双层剖析 | `packaging/openeuler/*` | `x86_64/aarch64/riscv64` `--offline` 通过 |
| | **Q30** | 全仓 `#![forbid(unsafe_code)]` 边界防御与引导 Linux 内核演进路线 | 全仓 Crates、`dtb.rs`、`rtc.rs`、`virtio_rng.rs` | 明确 `RV64FD` 与 `initramfs` 后续增量 |

---

## 类别一：RISC-V 特权架构与 Sv39 / PMP / Sstc 细节（Q01 – Q05）

### Q01：在 Sv39 三级（及 Sv48 四级）硬件页表遍历（PTW）中，你们如何严格处理规范地址（Canonical VA）、未对齐大页、`SUM/MXR/MPRV` 特权修饰位以及硬件原子 `A/D` 位更新？

- **【核心应答结论】**  
  SimCore 在 `crates/simcore-core/src/mmu.rs` 中依据 RISC-V Privileged Spec v1.12 实现了硬件页表遍历函数 `translate_vaddr_with_pt_track`，支持 `SATP_MODE_SV39 = 8`（`1 GiB / 2 MiB / 4 KiB` 三级页）与 `SATP_MODE_SV48 = 9`（扩展至 `512 GiB` 四级页），完整覆盖符号扩展规范地址校验、未对齐超页故障、取指与访存分离的 `MPRV/SUM/MXR` 权限检查，以及物理 DRAM 中叶页表项 `PTE.A / PTE.D` 位的原子写回。

- **【源码实现与边界取舍】**  
  1. **规范地址（Canonical VA）前置拦截**：`Sv39` 下由 `is_canonical_sv39(vaddr)` 检验 `(((vaddr << 25) as i64) >> 25) as u64 == vaddr`（`Sv48` 下由 `is_canonical_sv48` 检验高 16 位等于 `bit[47]`）；非规范虚拟地址在访问根页表前直接触发对应类型的 Page Fault（`12 / 13 / 15`）。
  2. **PTE 合法性与未对齐超页（Misaligned Superpage）检查**：逐级查表时，若保留高位 `PTE[63:54]` 非零（`PTE_RESERVED_HIGH_MASK = 0xFFC0_0000_0000_0000`）、`V == 0` 或出现保留权限组合 `(!R && W)`，直接触发缺页异常；当在 `level > 0` 命中叶子项（`R || X`）时，强制验证全部低阶页帧号 $\forall j < \text{level},\ \text{PPN}[j] == 0$，未对齐超页按规范返回 Page Fault。
  3. **取指与数据访存分离的 `MPRV / SUM / MXR` 语义**：`effective_data_priv(priv, mstatus)` 仅在 `Load/Store/AMO` 处于 `M` 态且 `mstatus.MPRV == 1` 时采用 `MPP` 特权级，而指令取指（`MmuAccessKind::Fetch`）始终使用当前 `hart.priv_mode`；S 态开启 `mstatus.SUM == 1` 时仅放行对 `PTE.U == 1` 页的数据读写，S 态从用户页取指一律禁止；开启 `mstatus.MXR == 1` 时允许 `Load` 读取只执行页（`X=1, R=0`）。
  4. **硬件原子 `A/D` 更新与范围取舍**：权限校验通过后，若 `PTE.A == 0` 或写操作遇到 `PTE.D == 0`，通过 `write_pte_phys` 在 `Dram` 中直接更新 64 位 PTE（当前选择硬件自动置位方案以兼容 Linux/rCore 常见配置，暂未单独拆分 `Svadu` 控制位）。

- **【实测指标与复现命令】**  
  - 覆盖 MMU 专项单元测试及 `Lab 3`（Sv39 高半核 `0xFFFF_FFC0_8000_0000` 跳转，`3,235` cyc）、`Lab 10`（CoW 缺页恢复，`10,579` cyc）、`Lab 11`（Sv48 四级分页）：
  ```bash
  cargo test -p simcore-core mmu --release
  ./target/release/simcore lab lab3_sv39_paging --difftest
  ```

---

### Q02：你们实现的 16 项硬件物理内存保护（PMP）如何处理 `NAPOT` 全空间编码、跨区间边界访存（Boundary Straddling）、`L=1` 锁定位以及 Sv39 隐式查表的物理保护？

- **【核心应答结论】**  
  我们在 `crates/simcore-hw/src/pmp.rs` 中采用 **128 位无符号字节区间（`u128`）** 实现了架构定义的 16 项 PMP（`pmpcfg0/pmpcfg2` + `pmpaddr0..15`），支持 `OFF/TOR/NA4/NAPOT` 四种模式、`0..16` 静态优先级、跨边界部分重叠拦截、`L=1` 对 M 态自身的权限与写锁定约束，并将 **Sv39/Sv48 硬件遍历页表时的隐式物理读** 纳入了 PMP 检查范围。

- **【源码实现与边界取舍】**  
  1. **`u128` 无溢出 `NAPOT / TOR` 解码**：`decode_pmp_range` 利用 `addr.trailing_ones()` 计算 `NAPOT` 区间长度 $2^{\text{ones}+3}$；当 `pmpaddr[i] == u64::MAX`（全 `1`，对应 OpenSBI 与 `Lab 9` 的全地址空间映射）时直接返回 `(0, u128::MAX)`，避免 64 位整数移位溢出。
  2. **跨 PMP 边界（Straddling）拦截**：在 `check_pmp_access` 按 `idx = 0..16` 顺序匹配时，计算 `[access_start, access_end)` 与 `[region_start, region_end)` 的交集。按照特权规范 3.7.1 节，只要访存与首个命中的 PMP 区间仅发生部分重叠（`!fully_contained`），无论特权级高低均返回 `false`，触发对应的 `AccessFault`（区别于虚拟内存 `PageFault`）。
  3. **M 态默认放行 vs S/U 态默认拒绝与 `L` 位锁定**：若 16 项均未匹配，`priv_mode == M` 默认放行，而 `S/U` 态默认拒绝（要求固件降权前像真实硬件一样显式配置 PMP）；一旦某项置位 `PMP_L (0x80)`，`CsrFile` 将忽略后续对该项配置与 `pmpaddr[i]`（在 `TOR` 模式下同时包含 `pmpaddr[i-1]`）的写入，直至机器复位 `reset()`。
  4. **隐式页表读保护**：在 `crates/simcore-core/src/mmu.rs` 中，硬件 PTW 每次读取 8 字节 `pte_pa` 均以监管态物理读权限（`priv_mode_u8 = 1, BusAccessKind::Load`）调用 `check_pmp_access`，防止 S 态通过构造页表物理指针越权读取 M 态隔离内存。

- **【实测指标与复现命令】**  
  ```bash
  cargo test -p simcore-hw pmp --release
  ./target/release/simcore lab lab9_rva23_sstc --difftest
  ```

---

### Q03：RVA23 中的 `Sstc` 扩展在硬件层面是如何消除传统时钟中断的 M 态陷入开销的？如果 S 态在未授权时直接读写 `stimecmp` 会发生什么？

- **【核心应答结论】**  
  传统 RISC-V 未设 S 态硬件定时器比较寄存器，S 态每次设定下一次时钟中断都需通过 `ecall` 陷入 M 态修改 `CLINT.mtimecmp`。SimCore 在 `crates/simcore-core/src/csr_file.rs` 中实现了 RVA23 必选的 **`Sstc`（Supervisor-mode Timer Interrupts）扩展**：当 M 态开启 `menvcfg.STCE` 与 `mcounteren.TM` 后，S 态直写 `stimecmp (0x14D)` 即可由硬件比较器直接驱动 `mip.STIP`，在 `Lab 9` 中完成 3 次定时中断且 **M 态陷入次数严格为 `0`**。

- **【源码实现与边界取舍】**  
  1. **双门控权限检查**：在 `CsrFile` 的 CSR 读写分发逻辑中，当非 M 态访问 `CSR_STIMECMP (0x14D)` 时，同时核查 `(menvcfg & MENVCFG_STCE) != 0`（bit 63）与 `(mcounteren & 0x2) != 0`（`TM` 位）；任一门控为 `0` 时立即触发 `Exception::IllegalInstruction (scause = 2)`。
  2. **硬件比较器直驱 `STIP` 逻辑**：在 `CsrFile::effective_mip(hw_irq, clint_mtime, enable_sbi)` 中，当 `MENVCFG_STCE` 置位时，`STIP` 位不再由软件写 `mip_sw` 控制，而是按周期求值硬件不等式：
     $$\text{STIP}_{\text{hw}} \iff (\text{menvcfg.STCE} == 1) \land (\text{clint\_mtime} \ge \text{stimecmp})$$
     同时屏蔽 M 态软件对 `mip.STIP` 的覆盖写入。条件满足且 `mideleg[5]`、`sie.STIE`、`sstatus.SIE` 开启时，`HartState::check_pending_interrupt` 直接向 S 态投递 `Interrupt::SupervisorTimer`；S 态处理函数执行一条 `csrw stimecmp, next_tick` 使 `clint_mtime < stimecmp`，当拍即解除中断挂起信号，省去往返 M 态的上下文保存开销。

- **【实测指标与复现命令】**  
  - `Lab 9` 在 M 态 `mtvec` 维护监控计数器 `m_trap_count`，S 态连续处理 3 次 `stimecmp` 时钟中断后校验 `m_trap_count == 0`（总周期 `7,400`）：
  ```bash
  ./target/release/simcore lab lab9_rva23_sstc --difftest
  ```

---

### Q04：当多路中断同时到达或核心处于 `WFI` 休眠时，中断仲裁与特权委托的精确规则是什么？内置 `SimSBI v1.0` 如何保证不劫持操作系统的正常 `U->S` 系统调用？

- **【核心应答结论】**  
  `crates/simcore-core/src/hart.rs` 遵循 RISC-V 特权规范 3.1.9 节实现了「目标特权级优先于同级中断号」的两级仲裁与 `WFI` 唤醒规则；`crates/simcore-core/src/sbi.rs` 仅在 **S 态（或无委托裸机兼容态）且 `a7` 匹配已注册 SBI 扩展 EID** 时拦截固件调用，对 U 态发起的 `SYS_WRITE (64)` 等操作系统调用原样交由硬件异常委托机制处理。

- **【源码实现与边界取舍】**  
  1. **`WFI` 独立于全局中断使能的唤醒条件**：在 `HartState::check_pending_interrupt` 中，只要局部使能交集 `(effective_mip & mie) != 0`，即使当前全局中断开关 `mstatus.MIE == 0` 或 `sstatus.SIE == 0`，也会立即清除 `self.wfi = false` 恢复顺序执行，符合内核“先关中断检查队列、若空则执行 `wfi` 等待唤醒”的标准同步模式。
  2. **两级中断优先级裁决**：将 `pending = mip & mie` 拆分为未委托集 `m_pending = pending & !mideleg` 与委托集 `s_pending = pending & mideleg`。未委托的 M 态中断在 `priv < M || mstatus.MIE == 1` 时优先于所有 S 态中断；同级内部按架构固定优先级 `MEI (11) > MSI (3) > MTI (7) > SEI (9) > SSI (1) > STI (5)` 选取，并在 `take_trap` 中支持 `Direct` 与 `Vectored`（`BASE + 4 * cause`）两种向量入口，陷入瞬间自动清空核内 `lr_reservation`。
  3. **`SimSBI v1.0` 拦截边界**：当 `priv_mode == User` 执行 `ecall` 且 `medeleg[8] == 1` 时，直接触发 `EnvCallFromU` 陷入 S 态 `stvec`（如 `Lab 4` 与 `SimOS` 系统调用）；仅当 S 态执行 `ecall` 且 `a7` 属于标准 SBI 扩展族（Legacy `0x00..0x08`、`Base 0x10`、`TIME`、`sPI`、`RFEN`、`HSM`、`SRST`、`DBCN`）时由 `handle_sbi_ecall` 响应并推进 `pc += len`；其余自定义 `a7` 返回 `SbiOutcome::NotHandled`，走标准 `EnvCallFromS` 异常路径。

- **【实测指标与复现命令】**  
  ```bash
  ./target/release/simcore lab lab4_preempt_sched --difftest
  ./target/release/simcore lab lab6_smp_spinlock --difftest
  ```

---

### Q05：当 32 位指令横跨两个 4KiB 虚拟页（前 2 字节可读可执行、后 2 字节缺页）时，`stval` 如何精确定位？Studio 实时刷新页表为何不会污染客户机 `A/D` 位？

- **【核心应答结论】**  
  启用 16 位 `RVC` 压缩扩展后，32 位指令仅按 2 字节对齐，可能跨越 `0x...FFE` 页边界。SimCore 在 `exec.rs` 中采用 **16 位半字（Parcel）两段式取指**：若高半字所在的下一页缺页，`sepc` 记录指令首地址 `pc`，而 `stval` 精确写入缺失半字所在的虚拟地址 `pc + 2`；同时页表检查器使用只读旁路 `inspect_sv39_page_table`，不修改 DRAM 中的 `PTE.A/D` 位，也不改变 TLB 统计计数。

- **【源码实现与边界取舍】**  
  1. **16 位 `RVC` 归一化与跨页两段式取指**：`crates/simcore-isa/src/decode.rs` 首先仅转换并读取 `pc` 处的首 2 字节 `lo16`。若 `lo16 & 0b11 != 0b11`，直接调用 `decode_rvc` 归一化为标准 `Instr` 变体并保留字长 `len = 2`（不访问 `pc + 2` 所在下一页，避免对紧邻未映射页产生误报缺页）；仅当 `lo16 & 0b11 == 0b11` 且跨页时才对 `pc + 2` 发起第二次 `Fetch` 地址转换，若失败则将 `tval` 设为 `pc.wrapping_add(2)`，使内核按需调页处理程序能够准确映射缺失的下一页。
  2. **U 型立即数预移位契约**：`Instr::Lui` 与 `Instr::Auipc` 在全仓统一维持 `(imm & 0xFFF) == 0` 的预移位不变量，保证解码、执行、汇编与反汇编四端一致。
  3. **无副作用页表重构与连续区间归并**：`crates/simcore-core/src/mmu.rs` 中的 `inspect_sv39_page_table` 仅持有不可变引用 `&Dram` 遍历三级（或 `Sv48` 四级）页表，并通过 `push_or_coalesce_mapping` 将同层级、同 `DAGUXWRV` 标志且虚实地址连续的相邻页表项归并为单条区间记录，便于前端直观阅读。

- **【实测指标与复现命令】**  
  ```bash
  cargo test -p simcore-isa rvc --release
  ./target/release/simcore tui lab3_sv39_paging --cmds "r 4000; pt; q"
  ```

---

## 类别二：SoftTLB 与宏操作融合超循环一致性保障（Q06 – Q10）

### Q06：在 100% 纯 Safe Rust（`#![forbid(unsafe_code)]`）且无 JIT 动态翻译的前提下，你们是如何将全系统吞吐率提升至 Linux `159.30 / 167.49 MIPS` 的？

- **【核心应答结论】**  
  常规全系统解释器的主要开销集中在每条取指/访存的三层 Sv39 页表查表，以及逐条指令分发循环的宿主分支预测缺失。SimCore 在 `crates/simcore-core/src/exec.rs` 与 `decode_cache.rs` 中将 **每核 `SoftTLB (uITLB/uDTLB)`**、**单页有界预解码基本块（`DecodedBlock`）** 与 **宏操作融合寄存器常驻超循环（Superloop）** 结合，在不引入平台相关 JIT 与 `unsafe` 代码的前提下，在 2 vCPU Linux 云主机实测实现 **`22.51x`（Sv39 分页）** 与 **`18.75x`（Bare 裸机）** 的吞吐提升。

- **【源码实现与边界取舍】**  
  1. **内联定长预解码基本块**：`DecodeCache` 采用 `2048` 个直接映射槽位（`slot = (paddr >> 1) & 2047`），每个 `DecodedBlock` 使用定长数组内联存放最多 `MAX_BLOCK_INSTRS = 16` 条指令及其融合后的 `FusedOp` 序列，运行期命中无堆内存分配开销。
  2. **每核微快表旁路转换**：每个 `HartState` 维护独立的 `uitlb`、`udtlb_r`、`udtlb_w`（`SoftTlbEntry`），命中时仅需比较 64 位虚拟页基址与同步纪元，即可直接定位 `Dram` 数组偏移。
  3. **突发超循环与工程取舍**：在 `Machine::run_steps` 中，当距离下次 `CLINT` 时钟到期仍有充足周期预算且无挂起中断/断点时，超循环在局部寄存器数组中连续执行基本块并按块批量更新计数器；一旦遇到 MMIO 访问、CSR 读写、系统指令或周期预算耗尽，立即返回 `BurstOutcome::FallbackSingleStep` 切换回精确单步路径。相比 QEMU TCG 动态二进制翻译，该方案峰值吞吐低于原生 JIT，但换取了跨 `x86_64/aarch64/riscv64` 零移植成本、全仓内存安全与逐块可验证的硬件缓存计数。

- **【实测指标与复现命令】**  
  - 2 vCPU Xeon Platinum 8259CL Linux `simcore bench` Release 实测（`1,920,795` 条退休指令）：Sv39 模式从无缓存 `7.08 MIPS` (`271.48 ms`) 提升至 **`159.30 MIPS` (`12.06 ms`，命中率 `99.98%`，`22.51x`)**；裸机模式从 `8.93 MIPS` 提升至 **`167.49 MIPS`（命中率 `100.00%`，`18.75x`）**；`openEuler 24.03 LTS` 容器实测分别为 **`124.88 MIPS` (`17.00x`)** 与 **`131.79 MIPS` (`14.34x`)**：
  ```bash
  ./target/release/simcore bench
  ```

---

### Q07：宏操作融合（Macro-Op Fusion）在将两条相邻 RISC-V 指令合二为一时，如何防范目标寄存器覆盖源寄存器的别名陷阱，并保证 `instret`、`PC` 与混合字长偏移准确？

- **【核心应答结论】**  
  参考超标量处理器前端宏操作融合思路，`decode_cache.rs` 中的 `compile_macro_fusions` 在基本块构建阶段静态识别 4 类高频相邻指令对（`LiConst`、`AuipcAddi`、`ShiftLeftAdd`、`AddiBranchZero`），通过显式寄存器非别名约束排除语义冲突，并在每个 `FusedOp` 中保存 `len1` 与 `len2` 原始字节长度（`2` 或 `4`），确保 16 位 RVC 与 32 位指令混排时 `PC`、`instret` 和周期计数保持准确。

- **【源码实现与边界取舍】**  
  1. **四类融合模式与寄存器别名守卫**：
     - `FusedOp::LiConst`：融合 `lui rd, hi` + `addi/addiw rd, rd, lo`（要求 `rd != 0` 且三处寄存器一致，构建期预先合成 64 位常量 `val`）；
     - `FusedOp::AuipcAddi`：融合 `auipc rd, hi` + `addi rd, rd, lo`（要求 `rd != 0` 且同寄存器，预计算偏移和 `delta = hi + lo`）；
     - `FusedOp::ShiftLeftAdd`：融合 `slli rd, rs1, shamt` + `add rd, a1, a2`——显式校验 `rd != 0 && ((a1 == rd && a2 != rd) || (a2 == rd && a1 != rd))`。若遇到 `slli t0, a0, 3; add t0, t0, t0`（左移结果自加，语义为 `<< 4`），因 `a1 == rd && a2 == rd` 不满足排他条件，自动放弃融合，避免错算；
     - `FusedOp::AddiBranchZero`：融合循环计数更新 `addi rd, rd, imm` + `bnez/beqz rd, offset`。
  2. **混合字长偏移与双指令计数**：在 `AddiBranchZero` 中，分支跳转基准严格取第二条分支指令的真实地址 `branch_pc = cur_pc + len1`，目标地址为 `branch_pc + branch_offset`，顺序直落地址为 `cur_pc + len1 + len2`，每次执行融合操作同步累加 `instret += 2`、`cycles += 2`。若当前剩余周期预算仅剩 `1` 拍，超循环自动退回单步模式执行首条指令，不越界多跑。

- **【实测指标与复现命令】**  
  - Sv39 基准负载动态执行 **`480,108`** 对融合宏操作，裸机基准构建 **`729`** 对静态融合对，通过 `DiffTest` 锁步校验：
  ```bash
  cargo test -p simcore-core decode_cache --release
  ```

---

### Q08：快表 `SoftTLB` 缓存 4KiB 页转换后，如何保证首次写干净页时不会漏写 `PTE.D` 位、写 CoW 共享只读页不会漏报 `StorePageFault`，且亚页级（如 4B `NA4`）PMP 保护不被绕过？

- **【核心应答结论】**  
  我们通过 **「读写分离的双数据微快表（`udtlb_r` vs `udtlb_w`）+ 后验入表规则 + 整页 PMP 均匀性检查函数 `pmp_allows_full_4k_page`」** 三项约束，确保 `SoftTLB` 在硬件脏位回写、写时复制缺页异常和细粒度 PMP 场景下与无缓存硬件查表语义一致。

- **【源码实现与边界取舍】**  
  1. **读写快表分离保护 `PTE.D` 与 CoW**：`HartState`（`crates/simcore-core/src/hart.rs`）分别维护只读快表 `udtlb_r` 与可写快表 `udtlb_w`。当程序（如 `Lab 10`）先用 `ld` 读取共享只读 CoW 页（`PTE_R=1, PTE_W=0`）或尚未写过的干净页（`PTE_W=1, PTE_D=0`）时，仅更新 `udtlb_r`，而 `udtlb_w.valid` 仍为 `false`。随后首次对该页执行 `sd` 时，`udtlb_w` 必然缺失并进入 `translate_vaddr_with_pt_track`：对 CoW 页正常触发 `StorePageFault (15)`，对干净可写页先在 DRAM 中置位 `PTE.D = 1`，之后才允许填入 `udtlb_w`。
  2. **多维上下文标签匹配**：`SoftTlbEntry` 同时匹配 `(satp, eff_priv, status_perm_bits = SUM | MXR, vpage, epoch)`，并且提取 VPN 时通过 `extract_vpn_for_satp` 区分 `Sv39`（27-bit VPN）与 `Sv48`（36-bit VPN），防止高低地址空间发生截断混叠。
  3. **亚页级 PMP 自动退避**：`crates/simcore-core/src/mmu.rs` 中的 `pmp_allows_full_4k_page` 检查目标 4KiB 物理页 `[page_start, page_start + 4096)` 是否被任意 PMP 区间边界从内部切分（`page_start < region_start || page_end > region_end`）。若存在内部切分（如 `NA4` 4 字节保护区），该函数返回 `false` 禁止该页填入 `SoftTLB`，回退至每次访存按真实字节宽度调用 `check_pmp_access`。

- **【实测指标与复现命令】**  
  ```bash
  ./target/release/simcore lab lab10_cow_demand_paging --difftest
  ```

---

### Q09：当内核在运行期动态修改页表项、执行自修改代码（SMC）或在多核 SMP 下出现直接映射槽位冲突时，`DecodeCache` 如何维护一致性？

- **【核心应答结论】**  
  `crates/simcore-core/src/decode_cache.rs` 采用 **「全局纪元 `fetch_epoch` + 1024 桶物理页纪元 `page_epochs` + 页表物理桶追踪 `pt_buckets` + SMP 块首物理地址校验」** 组合机制，以 $O(1)$ 开销处理动态页表更新、自修改代码失效、VirtIO DMA 代码加载与多核缓存槽位冲突。

- **【源码实现与边界取舍】**  
  1. **页表页写监测与全局纪元 $O(1)$ 失效**：`mmu.rs` 在页表遍历过程中将访问到的各级页表物理页记录到 `pt_buckets[1024]`。每当任一核心执行 `fence.i`、`sfence.vma`、远程 `SimSBI RFENCE`、修改 `satp/mstatus/pmp*`、触发 VirtIO MMIO DMA 写入，或对命中 `pt_buckets` 的页表页执行 Store/AMO 时，递增全局 `fetch_epoch` 并清空快表，无需逐槽扫描 `2048` 项缓存即可完成失效。
  2. **自修改代码（SMC）按页选择性失效**：每当 `DecodeCache` 从某物理页解码生成基本块时，置位 `page_has_code[bucket] = true`。普通栈帧与堆数据写命中 `page_has_code == false` 的页桶时不触发刷新；当 Store/AMO 写入含已缓存代码的物理页桶时，递增对应 `page_epochs[bucket]`，使该页关联基本块在下次取指核对 `page_epoch` 时自动重建。
  3. **多核 SMP 槽位别名校验**：在多核并发执行下，若他核将不同物理页的基本块写入同一直接映射槽位，`HartState::BlockCursor` 保存了 `block_start_paddr`，每次块内步进均核对 `slot_block.start_paddr == cursor.block_start_paddr`，防止读取被替换槽位的其他核心指令。

- **【实测指标与复现命令】**  
  ```bash
  cargo test -p simcore-core --release
  ./target/release/simcore lab --verify-all --difftest
  ```

---

### Q10：开启超循环快路径后，SimCore 如何在保持高吞吐率的同时维护 L1/L2 缓存与硬件 TLB 剖析器的命中/缺失计数一致性？

- **【核心应答结论】**  
  若超循环每条指令都执行组相联 LRU 查找，吞吐率会明显回落；若直接跳过，缓存剖析面板的统计结果就会偏离真实访存行为。我们在 `crates/simcore-hw/src/cache.rs` 与 `decode_cache.rs` 中引入了 **驻留代次计数器（Residency Generations: `l1i_gen / l1d_gen / hw_tlb_gen`）**，在热块确认驻留且未发生驱逐期间以 $O(1)$ 加法累计命中数，保证统计值与单步慢路径一致。

- **【源码实现与边界取舍】**  
  1. **驻留集合变动代次定义**：`CacheProfiler` 为 `L1-I`、`L1-D` 与 32 项 `TlbProfiler` 维护单调递增的代次计数。仅当发生缓存缺失替换（Miss/Eviction）或显式冲刷（Flush）导致驻留集合改变时，对应代次才递增 `1`（包含跨页半字取指发生 `L1-I` 缺失的情形）；纯命中访问不驱逐任何既有缓存行。
  2. **块级 `verified_l1i_gen` 与快表级 `tlb_gen` 校验**：基本块首次构建或代次失配重验时，模拟器对块内跨越的所有 64B 指令缓存行逐条执行 `CacheProfiler` 查找，成功后记录 `block.verified_l1i_gen = bus.cache.l1i_gen()`；同理 `SoftTlbEntry` 记录当时的 `tlb_gen`。后续超循环命中该块且代次未变时，块内全部缓存行必然仍在 `L1-I` 组内，直接执行 `l1i.hits += block.len as u64` 即可得到等价命中计数。

- **【实测指标与复现命令】**  
  ```bash
  cargo test -p simcore-hw cache --release
  ```

---

## 类别三：四发射乱序 ROB/PRF/LSQ STLF 与 TAGE/RPT/MESI 微架构建模（Q11 – Q15）

### Q11：四发射乱序核心 `OooCoreSim` 如何建模物理寄存器重命名（`RAT + PRF`）、消除 `7,720` 次假相关并保证空闲物理寄存器队列不发生死锁或提前释放？

- **【核心应答结论】**  
  `crates/simcore-pipeline/src/ooo.rs` 参考超标量乱序核后端结构，实现了 **4 路取指/重命名/派发/按序提交、64 项 ROB、96 个物理寄存器（PRF）、32 项动态发射队列（IQ）与多端口执行单元（3 ALU + 2 MEM + 1 MDU）**。在 `Lab 8 -O3` 内核负载上消除 **`7,720` 次 `WAR/WAW` 假数据相关**，实测 IPC 达到 **`2.721`（相对五级顺序流水线 `0.834` IPC 提升 `3.26x`）**。

- **【源码实现与边界取舍】**  
  1. **RAT 重命名与假相关统计**：`OooCoreSim` 维护 32 项寄存器别名表 `rat: [usize; 32]`（`x0` 固定映射至 `p0` 且恒就绪）。写非零目标寄存器 `rd` 时，先按 `rat[rs1]/rat[rs2]` 绑定源物理寄存器以保留真数据依赖 `RAW`，再从 `free_list` 分配新物理寄存器 `p_new` 更新 `rat[rd]`；同步对比未重命名条件下的 `arch_last_write_wb[rd]` 与 `arch_last_read_issue[rd]`，当指令提前于旧读写完成拍发射时计入 `stats.war_waw_eliminated`。
  2. **ROB 按序退休驱动的寄存器回收**：被 `rd` 新定义覆盖的旧物理寄存器 `p_old` 不能在新指令写回（`WB`）时立即释放，因为程序中位于两者之间的年长指令可能尚未读取 `p_old`。`OooCoreSim` 规定只有当覆盖它的新指令从 `ROB` 队头按序提交（`commit_cycle`）后，才令 `p_old.free_after_cycle = commit_cycle` 归还至单调有序的 `free_list`，并强制 `phys_regs >= 36`，避免重命名资源死锁。
  3. **模型定位与范围边界**：`OooCoreSim` 属于面向架构教学与瓶颈归因的退休指令流驱动（Trace-Driven）周期级时序模拟器，聚焦队列容量、端口争用、重命名与访存转发对 IPC 的定量影响，不模拟错误路径上的瞬态指令投机访存侧信道，亦不替代 Verilog/Chisel 门级 RTL 仿真。

- **【实测指标与复现命令】**  
  ```bash
  ./target/release/simcore run labs/lab8_sysc_shell/kernel.sc --pipeline ooo
  ./target/release/simcore bench
  ```

---

### Q12：`OooCoreSim` 中的 16 项加载存储队列（`LSQ`）是如何实现动态地址消歧、原子指令屏障保护与 1 周期 Store-to-Load Forwarding（`STLF`）的？

- **【核心应答结论】**  
  在栈帧保存恢复与结构体操作中，大量 `Load` 紧邻同地址 `Store` 出现。`OooCoreSim` 在 `crates/simcore-pipeline/src/ooo.rs` 中维护容量为 `16` 的滑动窗口访存队列 `lsq_entries`，支持年轻 `Load` 从在途最近的同地址 `Store` 以 **1 周期延迟** 直接转发数据（`STLF`），在 `Lab 8` 上命中 **`2,362` 次转发**，同时严格遵守原子指令与未知地址写的内存序屏障。

- **【源码实现与边界取舍】**  
  1. **逆向最近写搜索与 `STLF` 时序收敛**：访存指令派发时按程序序推入 `lsq_entries`（满则产生 `lsq_full_stalls`）。当年轻 `Load` 解析出地址 `load_addr` 后，从队尾向队头逆序扫描在途年长表项：若命中同地址 `Store`，则跳过外部缓存附加停顿 `extra_mem_stall`，直接令写回周期等于 $\max(t_{\text{issue}}, t_{\text{store\_data\_ready}}) + 1$，并置位 `stlf_hit = true`、递增 `stats.stlf_hits`。
  2. **原子操作与未决地址屏障（Memory Ordering Guard）**：`LsqEntry` 显式记录 `is_atomic` 与 `mem_addr: Option<u64>`。逆向扫描途中，若先遇到同地址或地址未知的在途原子指令（`OpClass::Atomic`，如 `amoswap.aq/rl`、`lr/sc`），或者遇到地址尚未解析的年长 `Store(None)`，扫描立即终止（`break`）并禁止跨屏障转发，等待前序操作就绪后再访问存储层次，确保多核同步原语的顺序一致性语义不被破坏。

- **【实测指标与复现命令】**  
  ```bash
  cargo test -p simcore-pipeline ooo --release
  ./target/release/simcore tui lab8_sysc_shell --cmds "r 2000; ooo; q"
  ```

---

### Q13：Seznec `TAGE` 预测器在索引长达 96 位的全局分支历史时如何做到 $O(1)$ 哈希更新？`altpred` 机制与 2-bit `u` 有用度平缓老化是如何工作的？

- **【核心应答结论】**  
  `crates/simcore-frontier/src/tage.rs` 实现了由 4096 项基础 Bimodal 表 $T_0$ 与 4 张带 10-bit 标签的几何历史表 $T_1 \dots T_4$（$L = [4, 12, 32, 96]$）组成的 `TagePredictor`，通过 **循环移位折叠寄存器（CSR Folded Hash）** 以 $O(1)$ 位运算更新长历史索引与双宽度防别名标签，在 `Lab 7` 上取得 **`97.78%` 准确率、`4.60` MPKI（相对静态预测基线降低 `97.3%`）**。

- **【源码实现与边界取舍】**  
  1. **$O(1)$ 循环移位折叠哈希**：每张标记表维护一个索引折叠寄存器 `csr_idx`（10-bit）和两个不同周期的标签折叠寄存器 `csr_tag0`（10-bit）、`csr_tag1`（9-bit，避免固定周期循环历史异或自抵消）。每当分支更新时，左移混入最新分支方向比特，并根据环形缓冲 `GHR[L]` 移出滑出窗口边界的历史比特，无需遍历 96 位历史数组。
  2. **`Provider` 与 `altpred` 弱表项仲裁**：并行匹配 $T_1 \dots T_4$，最长历史命中表作为 `Provider`，次长命中表（或 $T_0$）作为 `alt_pred`。当 `Provider` 处于刚分配的弱置信状态（3-bit 有符号计数为 `0` 或 `-1`）且全局 4-bit 自适应计数器 `use_alt_on_na >= 0` 时，改用 `alt_pred` 输出预测（计入 `stats.altpred_uses`），降低新表项冷启动期的误判率。
  3. **表项分配与周期性平缓老化**：误预测时在更长历史表（$k > \text{provider}$）查找 `u == 0` 表项分配；若候选表项 `u` 均大于 `0` 则递减 `u` 并记录 `allocation_failures`；每满 `aging_interval = 4096` 次条件分支，交替对 2-bit `u` 字段执行高低位掩码清零（`u &= 0b01` / `u &= 0b10`），实现有用度平缓衰减。

- **【实测指标与复现命令】**  
  ```bash
  cargo test -p simcore-frontier tage --release
  ./target/release/simcore bench
  ```

---

### Q14：硬件预取器可能因过度预取踢走热数据引发缓存污染，你们是如何设计四状态 `RPT` 状态机并定量测出 `0.38%` 缓存污染率的？

- **【核心应答结论】**  
  `crates/simcore-frontier/src/prefetcher.rs` 实现了 Chen & Baer 按 `PC` 索引的四状态引用预测表（`RptPrefetcher`），在抑制不规则访存盲目预取的同时，并行维护了一座 **纯按需影子缓存（Shadow Demand-Only Cache）与预取驱逐过滤器（Victim Filter）**，在 `Lab 7` 上实测预取准确率 **`98.86%`**、缺失覆盖率 **`97.75%`**、缓存污染率 **`0.38%`**。

- **【源码实现与边界取舍】**  
  1. **四状态置信自动机（`RptState`）**：
     - 首次观测某访存 `PC` 进入 `Init`；第二次记录步长 $\Delta = \text{addr} - \text{prev\_addr}$ 进入 `Transient`；第三次步长连续一致才转入 `Steady` 并按预取度 $D=2$ 发射 $\text{addr} + d \cdot \Delta$；
     - 在矩阵内层循环换行出现**单次步长变化**时，`Steady` 退回 `Init` 并保留原 `stride`，避免每次换行都重新经历冷启动；若在 `Init`/`Transient` 下再次失配（如随机指针跳转），则转入 `NoPred` 停止预取。
  2. **影子缓存对照度量污染率**：引擎同步驱动两座同参数（16 KiB、4 路组相联、64B 行）L1-D 模型：主缓存响应按需请求与预取填入，影子缓存仅响应真实按需请求。当主缓存因填入预取行而驱逐有效行 $V$ 时，将 $V$ 记入 `Victim Filter`；此后若按需访存访问 $V$ 在主缓存发生 **Miss**，且同一时刻影子缓存对 $V$ 发生 **Hit**，则将该次缺失归因为预取造成的 `pollution_misses`，由此计算污染率 $N_{\text{pollution}} / N_{\text{demand\_misses}}$。

- **【实测指标与复现命令】**  
  - `Lab 7`（`2,791` 次按需访存）：发出 `264` 次预取，命中 `261` 次（`98.86%`），净降低 L1-D 缺失 `97.72%`，污染率 `0.38%`：
  ```bash
  cargo test -p simcore-frontier prefetcher --release
  ```

---

### Q15：多核 `SMP MESI` 模型如何区分“真共享锁争用”与“64B 伪共享（False Sharing）”？双对数 `Berkeley Roofline` 模型如何自动判定性能瓶颈？

- **【核心应答结论】**  
  多核内核中，“真共享”需要改进同步算法（如退避锁或每核队列），而“伪共享”可通过 64 字节缓存行对齐填充消除。`crates/simcore-pipeline/src/mesi.rs` 通过记录每个 64B 缓存行内各核访问的 **字节偏移位图交集** 区分两类事件；`crates/simcore-frontier/src/roofline.rs` 纯 Rust 生成分层 L1/L2/DRAM 双对数 `<svg>` 屋顶图，自动给出五类瓶颈分类与优化方向。

- **【源码实现与边界取舍】**  
  1. **`MESI` 侦听协议与 64 位字节掩码判别**：`MesiCoherencySim` 模拟每核独立 L1-D 缓存在共享侦听总线上的 `Modified / Exclusive / Shared / Invalid` 状态转换及 `BusRd / BusRdX / BusUpgr` 事务（包含 `E -> M` 静默升级与远端 `M` 行写回干预）。同时为每条 64B 缓存行记录各核读写的行内字节位图 `per_hart_byte_mask[hart]`（`u64` 的 64 位对应行内 `0..63` 字节）。当多核交替写引发 `M -> I -> M` 乒乓时：
     - 若不同核心的字节位图两两按位与均为 `0`（读写同一缓存行内互不重叠的不同变量），标记为 **`false_sharing`**；
     - 若字节位图存在交集（如 `Lab 6` 双核竞争同一 4B `spinlock_word`），计入真共享 `ping_pong`。
  2. **分层 `Berkeley Roofline` 归因模型**：`RooflineModel` 根据负载算术强度 $I = \text{ops} / \text{bytes}$ 与实测吞吐 $P = \text{ops} / \text{cycles}$，对比 `RooflineCeilings`（预设 `scalar_5stage / dual_issue / ooo_4wide` 三档算力平顶与 L1/L2/DRAM 带宽斜率）：在脊点左侧（$I < I_{\text{ridge}}$）按缓存命中高度归类为 `MemoryBoundDRAM / L2 / L1`；在脊点右侧（$I \ge I_{\text{ridge}}$）若实测吞吐显著低于峰值屋顶，则归类为分支冲刷或串行依赖导致的 **`ControlStallBound`**。

- **【实测指标与复现命令】**  
  ```bash
  ./target/release/simcore run labs/lab7_branch_locality/kernel.S --pipeline ooo --roofline lab7_roofline.svg --kanata lab7.kanata
  ```

---

## 类别四：SysC 多遍优化编译器与 Zba/Zbb/Zicond 代码生成（Q16 – Q20）

### Q16：为什么你们选择自研 `SysC` 系统级C子集编译器？`SysC` 如何处理结构体自然对齐、指针缩放与硬件原语副作用屏障，其语言边界在哪里？

- **【核心应答结论】**  
  自研 `crates/simcore-compiler` 一方面消除了跨平台实验环境中安装外部 `riscv64-unknown-elf-gcc` 的依赖，另一方面使学生能够在浏览器与命令行中直接对照查看源码、三地址码（TAC IR）每一遍优化结果与最终 RV64/RVA23 汇编。通过自然对齐推导、按类型对齐的块拷贝及 IR 副作用屏障，`SysC` 可直接编写裸机内核与算法负载（`Lab 8` 与 `simos/apps/*.sc`）。

- **【源码实现与边界取舍】**  
  1. **自然对齐布局与对齐感知结构体拷贝**：`sema.rs` 支持 `u8/u16/i32/u32/i64/u64/char/void`、多级指针 `T*`、定长数组、UTF-8 字符串字面量与自引用 `struct`。字段偏移按 $\text{offset}_k = \lceil \text{cur} / \text{align}(T_k) \rceil \cdot \text{align}(T_k)$ 计算，指针加减 `p + idx` 自动乘以目标类型字节宽度；`ir.rs` 中的 `emit_memcpy` 同时检查结构体对齐度与偏移同余关系（如 `align == 4` 的 12B 结构体按 `lw/sw` 4B 分块搬运而非盲目发射未对齐 `ld/sd`）。
  2. **硬件内建原语与优化屏障**：内置 `mmio_read8..64`、`mmio_write8..64`、`csr_read/write/set/clear`、`ecall` 与 `asm("...")`。上述原语在 `TacInstr::has_side_effects()` 中均标记为具有外部可见副作用，优化遍不会将其作为死代码删除或跨分支投机外提。
  3. **子集范围取舍**：`SysC` 聚焦内核教学常用的强类型过程式系统编程子集，未引入宏预处理器（`#define/#include`）、浮点数、可变长数组（VLA）与函数指针间接调用，以保持编译器前端与优化器代码紧凑易读。

- **【实测指标与复现命令】**  
  ```bash
  ./target/release/simcore cc labs/lab8_sysc_shell/kernel.sc -O3 --emit-ir --emit-asm
  ```

---

### Q17：`SysC` 在未引入完整 SSA（\(\phi\) 函数）图的情况下，如何在 `-O2/-O3` 中安全实现跨循环常量/地址传播与局部公共子表达式消除（`CSE`），削减 `29.0%` 代码体积？

- **【核心应答结论】**  
  `crates/simcore-compiler/src/opt.rs` 采用 **「最多 24 轮不动点迭代 + 函数级单定义入口支配传播 + 基本块值编号（Local Value Numbering CSE）」** 方案，在保持 TAC IR 直观可读的同时，将 `Lab 8` 内核终端的 TAC IR 从 `446` 条降至 **`363` 条（`-18.6%`）**、`.text` 代码段从 `5,404 B` 降至 **`3,836 B`（`-29.0%`）**、执行周期从 `24,895` 降至 **`18,055`（`-27.5%`）**。

- **【源码实现与边界取舍】**  
  1. **保证循环安全的入口支配单定义传播（`pass_propagate_constants_and_copies`）**：不引入 $\phi$ 节点时，若把基本块变量盲目跨标号传播，容易覆盖循环回边重定义的值。我们的算法先扫描全函数统计每个虚拟寄存器 `VReg` 的静态定义次数 `def_count`；仅从**函数入口基本块（首条 `Label/Jump/Br` 之前，支配函数内所有块）且满足全局唯一定义 `def_count[v] == 1`** 的指令提取全局不变量 `dom_val`、`dom_slot_addr` 与 `dom_glob_addr`，再结合各基本块内部的局部传播与地址偏移合并（`AddrOfSlot(s, off0) + delta -> AddrOfSlot(s, off0 + delta)`），避免循环回边数据流污染。
  2. **强度削减与 `-O3` 交换律归一化局部 `CSE`**：`pass_fold_and_reduce` 将 2 的幂次乘除取模转换为单周期移位/按位与（`slli/srli/andi`）；`-O3` 的 `pass_local_cse` 对基本块内无副作用计算建立值编号键 `CseKey`，对满足交换律的二元算子（`Add/Mul/And/Or/Xor/Eq/Ne`）先将源操作数排序归一化，使 `a * 7 + b` 与 `b + a * 7` 命中同一编号并替换为 `Copy`，随后由拷贝传播与 `pass_eliminate_dead_defs` 清理冗余临时变量。

- **【实测指标与复现命令】**  
  ```bash
  cargo test -p simcore-compiler --release
  ```

---

### Q18：在 `-O3` 将条件分支转换为 RVA23 `Zicond` 无分支指令（`czero.eqz` / `czero.nez`）时，如何防止空指针解引用（`p ? *p : 0`）或除零（`d ? x/d : 0`）因提前求值而触发异常？

- **【核心应答结论】**  
  若将含有内存解引用或除法的条件分支无条件改写为双路求值再选择，当守卫条件不成立（如 `p == NULL`）时仍会执行 `*p` 引发缺页或访问异常。`crates/simcore-compiler/src/opt.rs` 中的 `pass_zicond_if_conversion` 实施了 **非陷阱纯值准入检查（Non-Trapping Purity Guard）**，仅转换纯算术/位运算菱形分支，带守卫语义的内存与除法分支原样保留条件跳转。

- **【源码实现与边界取舍】**  
  1. **菱形分支准入审查**：优化遍匹配 `BrZ cond, L_false -> [Then-Arm] -> Jump L_join -> L_false: [Else-Arm] -> L_join:` 结构，逐条检查真假两路分支内的指令：
     - 只要任意一路包含内存读写（`Load / Store`，可能触发缺页、PMP 故障或 MMIO 副作用）、除法或取模（`Div / Rem`）、函数调用（`Call`）或硬件内建原语，立即跳过该分支，不做无分支化；
     - 仅当两路均为纯寄存器无异常计算时，将其折叠为 `TacInstr::Select { dst, cond, then_val, else_val }`（计入 `OptStats::zicond_conversions`）。
  2. **后端 RVA23 `Zicond` 代码生成**：在 `crates/simcore-compiler/src/codegen.rs` 第 355–365 行中，将 `then_val`、`else_val`、`cond` 分别载入 `t0`、`t1`、`t2`，发射 3 条单周期无分支指令：
     ```riscv
     czero.eqz   t0, t0, t2      # 若 cond(t2) == 0 则将 t0 清零，否则保留 then_val(t0)
     czero.nez   t1, t1, t2      # 若 cond(t2) != 0 则将 t1 清零，否则保留 else_val(t1)
     or          t0, t0, t1      # 合并两路互斥结果写入目标虚拟寄存器
     ```
     单元测试覆盖 `cond = 0 / 1 / 任意非零整数` 及空指针/除零守卫用例，确认优化前后结果一致。

- **【实测指标与复现命令】**  
  ```bash
  cargo test -p simcore-compiler test_4 --release
  ```

---

### Q19：`SysC -O3` 如何将指针缩放寻址映射为 RVA23 `Zba` 指令，并支持完整 `B (Zba + Zbb + Zbs)` 位操作扩展？如何保证 `sh1add/sh2add/sh3add` 的源操作数顺序准确？

- **【核心应答结论】**  
  RISC-V `Zba` 规范中 `sh2add rd, rs1, rs2` 的定义为 `rd = rs2 + (rs1 << 2)`，即 **第一个源寄存器 `rs1` 为被左移的变址索引 `index`，第二个源寄存器 `rs2` 为不移位的基址 `base`**。我们在 `simcore-compiler`、`simcore-asm` 与 `simcore-isa` 三层统一了字段命名与编码映射，并在 `-O3` 下完整覆盖 **`B = Zba + Zbb + Zbs`（全部 40 条批准指令）+ `Zicond`**。

- **【源码实现与边界取舍】**  
  1. **IR 层与汇编窥孔双层 `Zba` 融合**：
     - `opt.rs` 中的 `pass_zba_scaled_add_fusion` 匹配 `t = Shl(index, k)`（$k \in \{1, 2, 3\}$，对应 `u16* / u32* / u64*` 步长）后接 `Add(base, t)` 或 `Add(t, base)` 的模式，生成具名结构体变体 `TacInstr::ShNAdd { dst, shift: k, index, base }`；
     - `codegen.rs` 第 341–351 行显式将 `index` 载入 `t0`、`base` 载入 `t1`，输出 `sh{1|2|3}add t0, t0, t1`，同时在 `-O3` 窥孔阶段归并相邻的 `slli + add` 序列。
  2. **`Zbb` 与 `Zbs` 内建位操作原语**：前端与 IR 原生支持 `Zbb` 原语 `clz(x)`、`ctz(x)`、`cpop(x)`、`rev8(x)`（大端序字节翻转）、`orc_b(x)`（字内非零字节并行掩码）、有符号/无符号 `min(a, b)` / `max(a, b)`，以及 `Zbs` 单比特原语 `bset(x, bit)`、`bclr(x, bit)`、`binv(x, bit)`、`bext(x, bit)`（在 `-O3` 下根据 `bit` 是否为常量自动选择 `bseti/bclri/binvi/bexti` 或寄存器版指令，在 `-O0..-O2` 下回退为标准 RV64IMAC 移位掩码序列以保持向后兼容）。

- **【实测指标与复现命令】**  
  ```bash
  cargo test -p simcore-compiler --test lab8_compile --release
  ```

---

### Q20：在后端窥孔优化与汇编链接阶段，你们在联调中排查过哪些典型边界缺陷？双遍汇编器如何处理任意 64 位常量与高半核 ELF64 镜像加载？

- **【核心应答结论】**  
  我们在联调测试中曾定位并修复过两处代表性边界问题：一是**内核函数局部栈帧达到或超过 `2048` 字节（超出 RISC-V 12-bit 有符号偏移 `[-2048, 2047]` 上限）时暂存器 `t6` 的窥孔活性冲突**；二是**外部高半核 ELF64 镜像在 `p_paddr == 0` 时按虚拟地址展开平面二进制导致的超大内存分配风险**（详见 `docs/process/` 工程记录）。

- **【源码实现与边界取舍】**  
  1. **大栈帧 `t6` 前向活性检查（`is_scratch_dead_after`）**：当 `frame_size >= 2048` 时，远距离栈槽读写需先生成 `li t6, offset; add t6, sp, t6`。若窥孔优化在折叠 `li t6, imm12` 时未检查后续指令是否仍依赖 `t6`，会破坏后续偏移寻址。我们在 `opt.rs` 的窥孔器中加入了基本块内前向活性扫描：仅当确认 `t6` 在下次被覆写或函数返回前不再被读取时才允许消去前置 `li t6`，并补充了 `48/48` 编译器回归测试验证 `-O0 == -O1 == -O2 == -O3` 执行等价。
  2. **任意 64 位 `li` 合成与高半核 `ELF64` 边界防护**：`crates/simcore-asm/src/assembler.rs` 的 `expand_li` 对 32 位常量采用 `hi = (imm + 0x800) >> 12` 补偿 `addi` 负低 12 位的符号扩展借位，对 64 位常量（如 `Sv39` `0xFFFF_FFC0_8000_0000` 或 `Sv48` `0xFFFF_8000_8000_0000`）递归拆分为移位累加序列；`elf.rs` 支持双向构建与解析 `EM_RISCV (243)` `.symtab/.strtab`，并在 `flatten_segments` 中对高半核规范虚址归一化且施加 `MAX_FLAT_BINARY_BYTES = 256 MiB` 容量上限保护。

- **【实测指标与复现命令】**  
  ```bash
  cargo test -p simcore-asm --release
  ```

---

## 类别五：4KB 稀疏脏页 Time-Travel 逆向调试、DiffTest 与 SimProbe 静态验证（Q21 – Q25）

### Q21：时间旅行逆向调试是如何实现 `743.2x` 内存压缩比（节省 `99.87%` 内存）的？向历史检查点回退时，如何防止“未来才被修改的脏页”残留泄漏到过去状态？

- **【核心应答结论】**  
  `crates/simcore-trace/src/timetravel.rs` 采用 **「稀疏非零基线页表 + 4KiB 写时差分脏页检查点 + 有界前向确定性重放」** 方案。在配置 `16.0 MiB` DRAM 的 `Lab 4` 多任务内核运行中采集 `58` 个检查点，总内存占用由全量拷贝的 `928.00 MiB` 降至 **`1.25 MiB`（`1,278.55 KiB`，单点平均 `22.04 KiB`，压缩比 `743.2x`）**，并通过两阶段基线覆写与确定性外设快照消除未来脏页残留。

- **【源码实现与边界取舍】**  
  1. **稀疏基线与 4KiB 块级差分**：加载初始镜像后，`TimeTravelLog` 按 `DRAM_PAGE_SIZE = 4096` 扫描内存，通过 8 字节对齐判零函数 `page_is_zero` 仅将非全零初始页存入 `baseline_pages: BTreeMap<u32, Vec<u8>>`。每隔 `snapshot_interval` 步采样时，仅保存相对初始基线发生修改的 4KiB 页 `(page_idx, 4096B)`、多核 `HartSnapshot` 与轻量外设快照。
  2. **两步还原防止未来脏页泄漏与外设确定性设计**：若检查点 $S_1$ 时仅第 5 页变脏，而后续执行到第 2000 步又修改了第 8 页，回退至 $S_1$ 时若只写回第 5 页，第 8 页就会残留后续写入的数据。因此 `restore_dram` 先将整个 DRAM 恢复至初始基线（非基线页清零、基线页写回 `baseline_pages`），再覆盖目标检查点 $S_k$ 的 `dirty_pages`，并按正确顺序恢复含 `L` 锁定位的 PMP 与外设寄存器。同时，`GoldfishRtc` 时间由 `epoch_ns + mtime * 100` 确定性导出，`VirtioRng` 硬件熵源使用固定可序列化种子（`SplitMix64`），确保前向重放 $\Delta = \text{target} - S_k.\text{instret}$ 步后状态完全可重现。

- **【实测指标与复现命令】**  
  ```bash
  cargo test -p simcore-trace timetravel --release
  ./target/release/simcore bench
  ```

---

### Q22：在标准 `GDB` 客户端执行 `reverse-stepi` / `reverse-continue` 或在 Studio/TUI 中回退查看内存时，如何避免调试器读取外设地址触发串口吞字或中断认领副作用？

- **【核心应答结论】**  
  `crates/simcore-cli/src/gdb.rs` 基于标准库 `TcpListener` 实现了 GDB Remote Serial Protocol（RSP）服务端，在 `qSupported` 握手中声明 `ReverseStep+;ReverseContinue+`，支持 `$bs`（逆向单步）与 `$bc`（逆向继续）；同时所有调试内存读取统一调用无副作用旁路 `peek_translate_vaddr` + `SystemBus::peek_bytes`，不改变外设内部队列与中断状态。

- **【源码实现与边界取舍】**  
  1. **GDB RSP 逆向命令与多核线程映射**：`GdbStub::handle_command` 将 SMP 核心 `0..N` 映射为 GDB 线程号 `1..=N`（支持 `qfThreadInfo`、`Hg`、`Hc`），支持硬件断点 `Z0/Z1`。收到 `$bs` 时回退 `1` 步（抵达起始步 `0` 时返回标准历史起点状态避免客户端死循环）；收到 `$bc` 时在容量 `65,536` 的轻量级轨迹缓冲中逆向检索最近一次命中的断点 PC 并调用 `TimeTravelLog` 恢复重放。
  2. **无副作用物理/虚拟内存读取（Peek Path）**：常规总线读 `0x1000_0000`（UART `RBR`）会消费接收字节、读 `0x0C20_0004`（PLIC `Claim`）会认领中断、读 `0x1000_2100`（`VirtioRng`）会推进 PRNG 状态。为此 `SystemBus` 及各外设均实现了纯只读 `peek_bytes` 接口；每次逆向回退完成后，会话层同步裁剪未来性能剖析栈并调用 `flush_soft_tlb()` 与 `decode_cache.invalidate_all()`，保持 GDB、TUI 与 Web Studio 三端视图一致。

- **【实测指标与复现命令】**  
  ```bash
  cargo test -p simcore-cli gdb --release
  ```

---

### Q23：香山（XiangShan）/ NEMU 风格的 `DiffTest` 锁步验证引擎在什么粒度比对哪些架构状态？11 阶实验 `91,570` 次锁步零偏差验证了哪些不变量？

- **【核心应答结论】**  
  `crates/simcore-frontier/src/difftest.rs` 实现了逐指令退休与陷阱提交边界的架构级协同仿真引擎 `DiffTestEngine`。开启 `--difftest` 后，启用 `SoftTLB + 宏操作融合超循环` 的被测机（DUT）与禁用一切快表/译码缓存的黄金参考机（REF）锁步推进，每步比对 **42 项架构状态**，在 11 阶教学实验（`91,570` 次提交）、`200×1000` 差分 Fuzz（`194,462` 指令）及 `SimOS` 套件（合计 **`690,239` 次提交**）上保持 **`0` 偏差（`0 divergences`）**。

- **【源码实现与边界取舍】**  
  1. **`ArchStateFrame` 锁步比对集合**：在每次指令提交或同步异常/异步中断陷入边界，逐字段比对 `hart_id`、`instret`、`pc`、`priv_mode`、32 个通用寄存器 `gpr[0..32]`，以及 7 个核心特权 CSR（`mstatus`、`sstatus`、`satp`、`mepc`、`sepc`、`mcause`、`scause`）。例如在 11 阶教学实验中，累计退休指令 `91,522` 条，叠加精确锁步比对的 `48` 次陷阱提交事件，合计完成 **`91,570`** 次完整状态帧核对。
  2. **按位异或差异定位与随机差分模糊测试补充**：一旦出现单比特不一致，引擎立即停止运行并输出 `DiffMismatchReport`，通过 `FieldDiff::xor_mask = expected ^ actual` 与 `flipped_bits()`（`popcount`）指出翻转比特位，附带最近退休指令环形轨迹；针对外设异步输入提供单次豁免接口 `skip_gpr_diff_once(rd)`。除固定实验外，仓库还结合随机指令序列差分测试验证解码器与快路径在角落输入下的一致性。

- **【实测指标与复现命令】**  
  ```bash
  ./target/release/simcore lab --verify-all --difftest
  ```

---

### Q24：类 eBPF 非侵入式动态探针 `SimProbeVm` 如何在加载期通过静态验证器保证有界步数终止、操作数栈不越界且不干扰客户机执行？

- **【核心应答结论】**  
  在客户机内核插入日志打印会改变代码地址、栈深与缓存行为。`crates/simcore-frontier/src/simprobe.rs` 在宿主侧实现了旁路字节码探针虚拟机 `SimProbeVm`，所有探针挂载前必须通过静态校验器 `SimProbeProgram::compile` 的 **无后向跳转长度约束** 与 **抽象解释栈深度推导**，在验证器约束下保证最坏 $\le 64$ 步内终止，且消耗 **0 个客户机周期与 0 字节客户机内存**。

- **【源码实现与边界取舍】**  
  1. **有界步数停机保证**：校验器要求指令条数满足 $1 \le |P| \le \text{MAX\_PROBE\_INSNS}\ (= 64)$；字节码指令集 `ProbeOp`（包含只读上下文加载 `LoadGpr/LoadCycle/LoadArg`、暂存槽读写 `StoreSlot/LoadSlot`、算术与比较、条件提前退出 `AbortIfZero`、计数表 `MapInc` 及延迟统计 `TimerStart/TimerStopRecord`）不包含任何循环或后向跳转操作码，单次触发最多顺序执行 $|P|$ 步即终止。
  2. **抽象解释栈深度与索引边界检查**：校验器在加载期静态推导每条指令执行前的操作数栈深度 $d_k$（初值 $d_0 = 0$），逐条验证 $d_k \ge \operatorname{pop}(op_k)$（防下溢 `StackUnderflow`）与 $d_{k+1} = d_k - \operatorname{pop}(op_k) + \operatorname{push}(op_k) \le \text{MAX\_PROBE\_STACK}\ (= 32)$（防上溢 `StackOverflow`），并检查 `LoadGpr(r)` 满足 $r < 32$、`Slot(s)` 满足 $s < 4$。通过校验的探针可挂载于 `OnPc`、`OnSymbol`、`OnTrap`、`OnSyscall`、`OnTlbMiss` 五类宿主事件钩子，输出 `CounterMap` 与安全钳位的 64 桶 `Log2LatencyHistogram`。

- **【实测指标与复现命令】**  
  ```bash
  cargo test -p simcore-frontier simprobe --release
  ```

---

### Q25：在操作系统内核频繁发生中断抢占与无栈帧叶函数跳转时，纯 Rust `SVG 火焰图` 如何保持影子调用栈准确？硬件故障注入器支持哪些容错测试场景？

- **【核心应答结论】**  
  简单匹配 `jal/ret` 在遇到异步中断陷入与 `sret/mret` 返回，或遇到汇编无栈帧辅助函数（Frameless Thunk）与尾调用时容易造成调用栈失衡。`crates/simcore-trace/src/profiler.rs` 为每个核心维护了 **陷阱感知的影子调用栈（Trap-Aware Shadow Call Stack）**，无需外部 Perl/Python 脚本即可直接生成 `<svg>` 火焰图与 Perfetto JSON；`fault.rs` 则提供按退休指令数确定性触发的 5 类硬件故障注入。

- **【源码实现与边界取舍】**  
  1. **调用栈回卷与陷阱帧隔离**：`ExecutionProfiler` 根据 `ELF64` `.symtab` 符号表将 PC 映射至函数区间，跟踪 `jal/jalr` 入栈与返回出栈（支持自动回卷尾调用与无栈帧叶函数跳转），并在异常/中断进入时压入独立的 `[TRAP: ...]` 标记帧（`on_trap_enter`）、在 `mret/sret` 时配对弹出（`on_trap_exit`），准确拆分各内核函数的 `self_cycles` 与 `inclusive_cycles`。输出 SVG 与 Perfetto JSON 时分别执行 XML 实体转义、空轨迹零除保护与 RFC 8259 字符串转义。
  2. **按 `instret` 确定性触发的 `FaultInjector`**：支持在指定 `trigger_instret` 注入 `FlipDramBit`（模拟内存单粒子比特翻转 SEU）、`InjectSpuriousIrq`（虚假外部中断测试 PLIC `Claim == 0` 处理分支）、`CorruptVirtioSector`（块设备扇区数据位翻转测试校验和逻辑）、`ForceTlbFlush` 与 `StallBusCycles`，便于可重复地测试驱动与内核容错代码。

- **【实测指标与复现命令】**  
  ```bash
  ./target/release/simcore run labs/lab4_preempt_sched/kernel.S --flamegraph lab4_flame.svg --perfetto lab4_trace.json
  ```

---

## 类别六：操作系统教学落地与 openEuler 生态适配（Q26 – Q30）

### Q26：实验 `Lab 10`（Sv39 按需调页 + `fork` 写时复制 CoW）如何在模拟器中完成闭环验证？针对学生编写缺页恢复代码时的常见错误，平台如何辅助定位？

- **【核心应答结论】**  
  在 `Lab 10`（`labs/lab10_cow_demand_paging`）中，代码在 `U <-> S` 特权级隔离下依次触发并恢复 `LoadPageFault (13)` 惰性零页分配与基于 Sv39 `RSW` 保留位（`bit 8`）的 `StorePageFault (15)` 写时复制分裂；当学生出现页表或返回地址错误时，可结合 **时间旅行回退至 Trap 前一瞬** 与 **Sv39 页表物理帧对比视图** 直接观察状态变化，避免面对黑屏死循环盲目猜测。

- **【源码实现与边界取舍】**  
  1. **按需调页与 CoW 缺页恢复流程（`10,579` 周期）**：
     - **惰性按需调页**：U 态首次读取 `VA 0x4000_2000`（叶 PTE `V = 0`）触发 `scause = 13`，S 态根据 `stval` 从物理页池分配清零 4KiB 页，填入 `PTE_USER_RW` 并执行 `sfence.vma va, zero` 后通过 `sret` 重试原 `ld` 指令；
     - **写时复制（CoW）分裂**：`VA 0x4000_3000` 初始映射至预填特征值的共享父物理页，设为只读并置位软件保留位 `PTE_COW_BIT = 0x100`（`W = 0`）。U 态首次 `ld` 直接命中；随后执行 `sd` 触发 `scause = 15`，内核检查 `RSW` 位后分配独立私有物理页、复制 4096 字节父页内容、将叶 PTE 更新为可写 `DAGU-WRV` 并清除 `COW` 位、执行选择性 `sfence.vma` 刷新 `SoftTLB`，最后验证虚拟地址读出新写入值且原父物理页内容保持不变。
  2. **两类典型学生错误的可视化诊断**：
     - **缺页返回前误写 `addi sepc, sepc, 4`**：在 `simcore tui` 中输入 `trap` 回退至陷入前再单步，可直观看到 `sret` 跳过了触发缺页的 `ld/sd` 指令；
     - **修改叶 PTE 后遗漏 `sfence.vma`**：在剖析面板中可见 `TLB Flush == 0` 且同一 `stval` 连续重复触发 `StorePageFault`。

- **【实测指标与复现命令】**  
  ```bash
  ./target/release/simcore tui lab10_cow_demand_paging --cmds "r 20000; trap; pt; q"
  ```

---

### Q27：你们的 10+ 阶实验与 `SimOS` 如何衔接《编译原理》《计算机体系结构》《操作系统》三门课程？若学生直接硬编码 `puts("[PASS]...")` 伪造通关输出，自动评测如何识别？

- **【核心应答结论】**  
  实验体系按模块依赖关系组织，使前序课程机制直接服务于后续内核实验（例如用 `SysC -O3` 编译诊断程序与分配器，在 `4-Wide OoO + MESI` 模型上量化 OS 自旋锁与分页访存开销）。在自动评测上，平台组合了 **「串口输出校验 + 受控停机退出码 + `DiffTest` 锁步等价检查 + 宿主侧 `SimProbe` 架构轨迹核验」**，单纯打印字符串无法通过过程检查。

- **【源码实现与边界取舍】**  
  1. **三阶段 16 周递进课程映射与 `SimOS` 集成负载（`docs/teaching-guide.md`）**：
     - **第 1–5 周（裸机、中断与虚存基础）**：`Lab 1` UART 轮询 -> `Lab 2` CLINT 时钟与异常委托 -> `Lab 3` Sv39 恒等与高半核双映射跳转；
     - **第 6–10 周（进程调度、块设备与多核同步）**：`Lab 4` 136B PCB `swtch` + 272B TrapFrame 抢占轮转 -> `Lab 5` VirtIO-Blk 三段描述符链 DMA -> `Lab 6` 双核 `SimSBI HSM` 唤醒与 `amoswap.aq/rl` 自旋锁 MESI 乒乓分析；
     - **第 11–16 周（微架构局部性、编译优化与高阶虚存）**：`Lab 7` LFSR/Stride 负载下 `TAGE/RPT/Roofline` 剖析 -> `Lab 8` `SysC -O0..-O3` 内核诊断终端 -> `Lab 9` RVA23 `Zba/Zbb/Zicond + Sstc` 零陷入定时器 -> `Lab 10` Sv39 按需调页与 CoW -> `Lab 11` Sv48 四级分页、`Zbs` 位图分配器与 `VirtIO-RNG` 熵源，以及集成 `Sv39 + Sstc + Goldfish RTC + U 态系统调用` 的 `SimOS v1.0` 微内核。
  2. **基于宿主侧 `SimProbeVm` 的过程性校验**：评测脚本可在宿主侧挂载对客户机透明的探针：例如在 `Lab 3/11` 校验 `OnPc` 是否真正跳入高半核虚拟地址区间；在 `Lab 6` 核查双核均产生退休指令且共享计数器内存值为 `200`；在 `Lab 9` 核查 M 态陷阱计数为 `0`；在 `Lab 10` 挂载 `OnTrap` 核验真实触发并恢复了 `scause = 13` 与 `scause = 15`。

- **【实测指标与复现命令】**  
  ```bash
  ./target/release/simcore lab --verify-all --difftest
  ```

---

### Q28：高校部署的 openEuler 实验云服务器通常只开放 `SSH (:22)` 端口且无图形桌面，你们是如何在零 `ncurses/ratatui` 依赖下实现 `simcore tui` 终端调试座舱的？

- **【核心应答结论】**  
  针对高校机房与远程 openEuler 服务器常见的纯 SSH 无桌面环境，我们在 `crates/simcore-cli/src/tui.rs` 中仅使用 Rust 标准库实现了 **ANSI/VT100 多窗格终端调试器 `simcore tui`**，无需开放额外 HTTP 端口或配置 X11 转发，单进程常驻内存低于 **`15 MiB`**，适合多学生账号并发登录实验。

- **【源码实现与边界取舍】**  
  1. **五窗格 ANSI 同步布局**：`tui.rs` 通过标准终端转义序列在 `80x24+` 窗口内分栏显示：① 顶部状态栏（周期、特权级、`SoftTLB` 命中率、`4-Wide OoO` IPC）；② 32 个 GPR 与核心特权 CSR 面板（高亮相对上一拍发生变化的寄存器）；③ 当前 PC 上下文反汇编与断点标记；④ 无副作用重构的 `Sv39/Sv48` 页表映射表或物理内存十六进制视图；⑤ 底部 `UART0` 串口输出与提前刷新的命令提示符 `simcore-tui>`。
  2. **交互命令与批处理脚本双模式**：支持正向单步 `s [N]`、时间旅行逆向倒退 `b [N]`、回退至最近异常前一瞬 `trap`、切换核心 `hart <0..7>`、查看页表 `pt`、查看内存 `mem <addr>` 与乱序流水线时间轴 `ooo`；同时支持 `--cmds "s 5; b 2; ooo; pt; q"` 非交互批处理模式，便于自动化回归测试。

- **【实测指标与复现命令】**  
  ```bash
  ./target/release/simcore tui lab9_rva23_sstc --cmds "s 5; b 2; ooo; pt; q"
  ```

---

### Q29：常规 Rust 项目常依赖较多 `crates.io` 第三方库，不易通过 openEuler OBS / EulerMaker 断网构建；SimCore 在 openEuler 24.03 LTS 多架构适配与 `perf` 协同剖析上做了哪些工作？

- **【核心应答结论】**  
  SimCore 全工作空间外部第三方依赖数量为 **`0`**，无需额外制作离线 `vendor` 源码包，即可在断网隔离环境下的 openEuler 22.03 / 24.03 LTS（支持 **`x86_64`、鲲鹏 `aarch64`、`riscv64`**）上直接使用发行版自带 `rust/cargo` 执行 `--offline` 编译，并配套了标准 RPM `simcore.spec`、多阶段容器与 **宿主机 Linux `perf` + 客户机 `FlameGraph/Roofline` 双层剖析脚本**。

- **【源码实现与边界取舍】**  
  1. **跨架构大小端显式序列化**：全仓不使用依赖宿主字节序的裸指针类型双关，所有 `ELF64`（小端）、`VirtIO` 描述符环（小端）与 `FDT v17 .dtb` 设备树（大端魔数 `0xd00dfeed`）均通过标准库 `from_le_bytes` / `to_be_bytes` 显式编解码，保证在 `x86_64`、鲲鹏 `aarch64` 与 `riscv64` 上运行结果一致。
  2. **openEuler 打包与双层性能剖析（`packaging/openeuler/`）**：
     - `simcore.spec`：配置 `ExclusiveArch: x86_64 aarch64 riscv64` 与 `License: MulanPSL-2.0 AND CC-BY-SA-4.0`，在 `%build` 与 `%check` 阶段启用 `--offline` 执行测试与实验锁步校验；
     - `Dockerfile.openeuler`：基于 `openeuler/openeuler:24.03-lts` 分阶段构建，运行镜像采用非特权用户 `simcore` 并配置 `/api/state` 健康探针；
     - `install_openeuler.sh perf-bench`：在宿主机侧利用 openEuler `perf stat` 采集硬件 PMU（`instructions/branches/branch-misses`）观测宏操作超循环对宿主分支预测的改善，在客户机侧同步导出内核 SVG 火焰图与 Berkeley Roofline 图谱。

- **【实测指标与复现命令】**  
  ```bash
  cargo build --workspace --release --offline
  cargo test --workspace --release --offline
  ```

---

### Q30：你们自行实现了精简版 HTTP/1.1 服务、JSON 序列化与 ELF 解析器且全仓启用 `#![forbid(unsafe_code)]`，如何控制边界输入风险？距离引导完整 Linux / openEuler RISC-V 内核还需要补充哪些特性？

- **【核心应答结论】**  
  全仓所有 Crate 入口均声明 `#![forbid(unsafe_code)]`，借助 Rust 借用检查与切片边界校验避免内存越界与悬垂指针；自研协议栈聚焦本地教学工作台所需的最小完备子集并设置了输入长度上限。在全系统硬件完备度上，引导 Linux 所需的特权级、分页、SBI 与基础外设均已就位，后续主要增量是补齐 `RV64FD` 浮点扩展与 `initramfs` 挂载支持。

- **【源码实现与边界取舍】**  
  1. **零 `unsafe` 边界防御与工程取舍**：
     - `crates/simcore-asm/src/elf.rs` 解析外部 ELF64 时，对段头偏移、符号表索引与分配尺寸均使用 `checked_add`、`saturating_add` 与切片 `.get(..)` 校验，遇到畸形或截断文件直接返回 `Err(String)`；
     - `crates/simcore-cli/src/server.rs` 与 `json.rs` 面向本地单机/容器教学场景实现精简 HTTP/1.1 子集（正确处理 `HEAD` 空响应体、限制最大 `Content-Length` 防溢出、严格转义 JSON/SVG 输出），而非替代公网高并发反向代理；前端 `web/` 不引用任何外部 CDN 资源，支持完全离线运行。
  2. **引导标准 Linux / openEuler RISC-V 内核的现状与后续路线**：
     - **已完成的基础设施**：① `RV64IMAC` + 批准版 `B (Zba/Zbb/Zbs)` + `Zicond` + `Zicsr/Zifencei`；② `M/S/U` 特权级、异常/中断委托与 `Sstc` 监管态直通时钟；③ 16 项硬件 `PMP`；④ `Sv39` 与 `Sv48` 分页 MMU（含巨页校验、`SUM/MXR/MPRV`、原子 `A/D`）；⑤ `SimSBI v1.0`（含多核 `HSM`、`RFENCE`、`sPI`、`TIME`、`SRST`、`DBCN`）；⑥ QEMU `virt` 兼容总线上的 `CLINT`、`PLIC`、`NS16550A UART`、`VirtIO-Blk v2`、`VirtIO-RNG` 硬件熵源（`0x1000_2000`, IRQ 2）、`Goldfish RTC` 实时钟（`0x0010_1000`, IRQ 11）以及动态生成的 FDT v17 `.dtb`（包含 `rv64imac_zba_zbb_zbs_zicond_zicsr_zifencei_sstc` ISA 字符串）；⑦ Linux 下 `159.30 MIPS`（`openEuler 24.03 LTS` 容器 `124.88 MIPS`）的分页仿真吞吐率。
     - **明确尚未覆盖的后续增量**：① 实现 `RV64FD` IEEE-754 单双精度浮点寄存器组（`f0..f31`、`fcsr`）及 `mstatus.FS` 脏状态联动，以运行常规带硬浮点编译的 Linux 用户态程序；② 在启动加载器与设备树 `/chosen` 节点中增加外部 CPIO `initramfs` 镜像地址注入（`linux,initrd-start/end`）。

- **【实测指标与复现命令】**  
  ```bash
  grep -rn "forbid(unsafe_code)" crates/*/src/lib.rs crates/*/src/main.rs
  ```
