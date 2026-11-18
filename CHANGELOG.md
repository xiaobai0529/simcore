# 更新日志 (Changelog)

本文件记录 SimCore 各阶段主要功能演进与缺陷修复。版本号遵循语义化版本（SemVer）约定。

## [0.4.0] - 2026-11-18

### 新增特性
- **完整 RISC-V B 与 Zicond 扩展**：补全 `Zbs` 8 条单比特指令（`bclr`/`bext`/`binv`/`bset` 及其立即数变体），与 `Zba`（8 条）、`Zbb`（24 条）共同实现完整批准版 `B` 扩展（40 条指令）及 `Zicond`（2 条）。
- **`Sv48` 四级虚存与 `VirtIO-RNG`**：`simcore-core`、`simcore-asm` 与 `SimCore Studio` 支持 `SATP.MODE = 9`（48 位规范地址检查、四级页表遍历与无副作用映射内省）；`simcore-hw` 新增确定性 `VirtIO-RNG` 设备（`0x1000_2000`, `PLIC IRQ 2`）。
- **Lab 11 与 `SimOS v1.0`**：新增 `lab11_sv48_virtio_rng`（Sv48 高半核跳转 + Zbs 位图页框分配 + VirtIO-RNG 熵源），新增独立综合微内核 `simos/kernel/simos_v1.S`、`mkfs_simfs.py` 与 3 个 `SysC` 系统应用。
- **随机差分验证器 `simcore-fuzz`**：新增受约束随机指令生成与 `DiffTest` 锁步验证子命令 `simcore fuzz`。
- **工程流水线与答辩套件**：新增 `Makefile`、`.gitlab-ci.yml`、`.github/workflows/ci.yml`、`scripts/verify_contest_ready.py` 与 `presentation/` 离线答辩资料。

### 缺陷修复
- 修复硬件 `PMP` 在未锁定 M 模式下跨边界访存未触发异常的问题（对齐 Privileged Spec §3.7.1）。
- 修复 `Goldfish RTC` 写入 `RTC_ALARM_HIGH` 时在低 32 位尚未更新前提前触发中断的问题。
- 修复 `CSR_MIP`/`CSR_SIP` 执行 `csrrs`/`csrrc` 读改写时将硬件 `SEIP`/`STIP` 永久锁存进 `mip_sw` 的问题。
- 修复 `SysC` 编译器多字节 UTF-8 字符串转义、未对齐结构体拷贝宽度与 `simcore-trace` 包装函数栈帧跟踪边界。

---

## [0.3.0] - 2026-11-18

### 新增特性
- **Coupled `SoftTLB + Macro-Op` 融合超循环**：在 `simcore-core` 中引入按权限快照标记的 `uITLB`/`uDTLB` 与宏操作融合超循环，Sv39 S 态实测吞吐提升至 `324.86–329.77 MIPS`。
- **四发射乱序微架构模型**：在 `simcore-pipeline` 中新增 `OooCoreSim`（`ROB=64, PRF=96, IQ=32, LSQ=16`），支持寄存器重命名、动态唤醒与 Store-to-Load Forwarding，并提供 5 级顺序 / 2 发射 / 4 发射乱序横向对比。
- **`SysC -O3` 优化后端与 Roofline 分析**：支持基本块局部 CSE 与 `Zba`/`Zbb`/`Zicond` 代码生成；`simcore-frontier` 新增 Berkeley 对数坐标 `Roofline` 分析器与 `<svg>` 导出。
- **Sstc、PMP 与 Goldfish RTC**：支持 `menvcfg.STCE` 与 `stimecmp` 零 M 态陷入时钟、16 项硬件 `PMP` 与 `Goldfish RTC`（`0x0010_1000`）。
- **Lab 9–10 与 `simcore tui`**：新增 RVA23/Sstc 实验与 Sv39 按需调页 + Copy-on-Write 实验，新增面向 SSH 终端的 ANSI 多窗格调试器 `simcore tui`。

---

## [0.2.0] - 2026-11-18

### 新增特性
- **双遍汇编器与 `SysC` 编译器**：实现 `simcore-asm`（支持 `ELF64` `.symtab` 生成/加载）与 `simcore-compiler`（`-O0/-O1/-O2` 多遍优化）。
- **多核 SMP 与 `SimSBI`**：`simcore-core` 支持 1–8 核对称多处理、`SimSBI`（`TIME`/`IPI`/`RFENCE`/`HSM`/`SRST`）及基础 `DecodeCache`。
- **微架构与可观测前沿套件**：集成 5 种硬件分支预测器（含 Seznec `TAGE`）、`RPT` 步长预取、`MESI` 侦听一致性、4 KiB 脏页 `Time-Travel` 逆向调试、`SVG FlameGraph`、`Perfetto`、`Kanata v0004`、`DiffTest` 与 `SimProbe` 虚拟机。
- **统一 CLI、GDB RSP 与离线 Studio**：提供 `simcore` 统一命令行、`GDB RSP` 逆向调试（`$bs`/`$bc`）与纯离线 `SimCore Studio` Web 工作台。

---

## [0.1.0] - 2026-11-18

### 新增特性
- 完成 `simcore-isa`（`RV64IMAC + Zicsr + Zifencei` 编解码与反汇编）与 `simcore-hw`（`DRAM`、`16550A UART`、`CLINT`、`PLIC`、`VirtIO-Blk`、`FDT` 与 `L1/L2/TLB` 统计器）。
- 完成总体设计大纲、开源协议（`MulanPSL-2.0` / `Apache-2.0` / `CC-BY-SA 4.0`）与 openEuler 24.03 LTS RPM/容器打包规范。
