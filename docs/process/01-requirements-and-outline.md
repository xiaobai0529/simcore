# 阶段一过程记录：需求分析、架构权衡与接口契约设计

- **阶段编号**：Stage 01
- **所属项目**：SimCore — 面向操作系统教学与系统剖析的 RISC-V 全系统模拟器
- **参赛队伍**：复旦大学 `SimCore`（`T2026102469913154`）
- **文档许可**：CC-BY-SA 4.0（详见根目录 `LICENSE-DOCS`）

---

## 1. 阶段目标与赛题需求拆解

在项目启动的第一阶段，团队围绕《2026 全国大学生计算机系统能力大赛操作系统设计赛华东区域赛技术方案》中 **“操作系统应用开发赛道 — 方向（1）：基于开源操作系统（如 openEuler 等）开发系统模拟器工具”** 的各项技术指标与评审维度进行了系统梳理，凝练出四项核心工程约束：

1. **知识综合度要求**：必须有机融合**编译技术**（词法语法分析、伪指令展开、双遍重定位、基本块译码缓存）、**计算机体系结构**（RV64IMAC 变长指令集、M/S/U 特权级、中断控制器、多级 Cache/TLB 组织）与**操作系统原理**（Sv39 页表管理、异常/系统调用分发、多任务上下文切换、VirtIO 块驱动）。
2. **教学赋能价值要求**：不能仅做一个命令行“黑盒解释器”，必须直击高校 OS 实验课中“页表配置出错无从排查”、“中断委托链路不可见”、“TLB/Cache 刷新开销无体感”三大痛点，提供实时、非侵入式的浏览器可视化内省工作台与配套递进式微内核实验。
3. **openEuler 原生生态融合要求**：工具需在 openEuler 22.03 / 24.03 LTS（涵盖 `x86_64` 与鲲鹏 `aarch64` 架构）上原生编译、打包为标准 RPM 软件包、支持容器化一键拉起，并能与 openEuler 内核的 `perf` 性能子系统协同工作。
4. **赛事合规与隐私安全要求**：源代码采用 `MulanPSL-2.0 / Apache-2.0` 开源协议，全部文档采用 `CC-BY-SA 4.0` 协议；仓库版本控制必须从初始化起严格隔离本地报名表与个人敏感数据。

---

## 2. 关键架构决策记录（Architecture Decision Records, ADRs）

### ADR-01：目标指令集与平台选型 —— `RV64IMAC + Privileged v1.12 + Sv39 + QEMU-virt`

- **背景与备选方案**：
  - *方案 A*：自定义简化教学指令集或仅实现 RV32I 用户态子集；
  - *方案 B*：完整实现 64 位 `RV64IMAC + Zicsr + Zifencei`、M/S/U 三特权级、Sv39 三级页表 MMU 及兼容 QEMU `virt` 的物理外设布局。
- **决策结果**：选择 **方案 B**。
- **权衡依据**：
  - 国内主流高校操作系统实验（如 rCore-Tutorial、xv6-riscv、复旦大学操作系统实验课程）普遍采用 `RV64GC/IMAC` 与 QEMU `virt` 地址空间（`0x8000_0000` DRAM 入口、`0x1000_0000` 16550A UART、`0x0200_0000` CLINT、`0x0C00_0000` PLIC、`0x1000_1000` VirtIO-MMIO）。
  - 支持 16 位 RVC 压缩指令与 `ELF64` 加载器意味着标准 `rustc`（`riscv64gc-unknown-none-elf` / `riscv64imac-unknown-none-elf`）及 `riscv64-unknown-elf-gcc` 编译出的真实教学内核无需修改链接脚本即可在 SimCore 中加载并接受白盒剖析。

### ADR-02：依赖管理策略 —— 全工作空间 100% 零第三方 Crate 依赖（Pure `std` Rust）

- **背景与备选方案**：
  - *方案 A*：引入 `tokio`/`axum`/`serde`/`goblin`/`clap` 等数十个外部第三方库；
  - *方案 B*：全工作空间八个核心 Crate 的 `[dependencies]` 均保持为空，基于 Rust `std` 标准库自主实现全部编译器、微架构仿真、剖析器与协议栈。
- **决策结果**：选择 **方案 B（纯标准库零外部依赖）**。
- **权衡依据**：
  1. **openEuler RPM 离线沙箱原生兼容**：标准 openEuler `rpmbuild` 与 EulerMaker 构建环境默认禁止编译期联网下载外部依赖。零外部依赖使得 `cargo build --release --offline` 开箱即用，无需附带数十 MB 的第三方 `vendor.tar.gz`，大幅提升代码审查透明度；
  2. **教学可读性与原创纯粹性**：手写 `SysC` 优化编译器、`ELF64` 解析器、大端序 `FDT (.dtb)` 生成器、SVG 火焰图渲染器、`HTTP/1.1 + JSON` 序列化层与 `GDB RSP` 协议状态机均保持高内聚纯 Rust 实现，无宏展开黑魔法，极易阅读与验证；
  3. **编译速度与确定性**：全量冷编译与百余项单元/集成测试可在数秒内完成。

### ADR-03：执行引擎权衡 —— 精确解释器 + 基本块译码缓存（Basic-Block Decode Cache）

- **背景与备选方案**：
  - *方案 A*：逐指令纯取指-译码-执行循环（实现最简单，但每次循环均需重复位域切分与符号扩展，吞吐率受限）；
  - *方案 B*：平台相关 JIT 动态二进制翻译（如生成宿主机 x86_64 机器码，但破坏跨架构可移植性，难以在 openEuler `x86_64` 与鲲鹏 `aarch64` 上维护统一安全代码，且不利于单步教学回溯与精确周期统计）；
  - *方案 C*：架构无关的强类型 `DecodedInstr` **基本块译码缓存（Decode Cache）** + 快速单步切换。
- **决策结果**：选择 **方案 C**。
- **权衡依据**：
  - 在不含 `unsafe` 内存映射可执行页的前提下，缓存按物理地址索引的预译码指令块，直接消除热点循环中 16/32 位变长指令边界判断与立即数拼接开销；
  - 完全保留对 `L1-I/L1-D/L2` Cache 模拟器、Sv39 TLB、硬件断点及异常精确 `epc`/`tval` 的可观测性，并在 `FENCE.I` 与内存写命中代码页时执行精确失效，兼顾速度、安全与跨平台一致性。

### ADR-04：前后端可视化解耦 —— 无副作用窥探接口（Side-Effect-Free Introspection）+ 零 CDN Web 前端

- **设计要点**：
  - 在硬件总线 `SystemBus` 中严格区分**架构访存路径**（`read_u*` / `write_u*`，会触发 UART FIFO 弹出、PLIC Claim 状态改变及 Cache 计数更新）与**调试窥探路径**（`peek_bytes`，只读无副作用）；
  - Web 前端（`web/index.html`、`web/style.css`、`web/app.js`）禁用任何外部 Google Fonts 或第三方 JS/CSS CDN 链接，确保在无外网连接的高校内网实验室、赛场演示环境及 openEuler 离线容器中均能 100% 正常渲染，并内置离线演示状态机以便独立预览。

---

## 3. 核心模块划分与接口契约冻结

为支持后续阶段各子模块的并行开发与独立单元测试，本阶段冻结了八大 Rust Crate 与前端 REST API 的核心契约：

```mermaid
flowchart LR
    ISA["simcore-isa\nPrivMode | Trap | Instr\ndecode | encode_u32 | disassemble"] --> HW["simcore-hw\nSystemBus | Dram | Uart16550\nClint | Plic | VirtioBlk\nCacheProfiler | build_virt_dtb"]
    ISA --> ASM["simcore-asm\nassemble_source | load_elf64"]
    ISA --> CORE["simcore-core\nMulti-Hart SMP | SimSBI\nSv39 Mmu | DecodeCache"]
    COMP["simcore-compiler\nSysC Lexer/Parser/TAC IR\nO0/O1/O2 Optimizer | Codegen"] --> CLI["simcore-cli\nCLI | HTTP /api/* | GDB RSP | Grader"]
    PIPE["simcore-pipeline\n5-Stage/Dual-Issue Timing\nBranchPredictor | SMP MESI"] --> CORE
    TRACE["simcore-trace\n4KB Time-Travel Rewind\nSVG FlameGraph | FaultInjector"] --> CORE
    HW --> CORE
    ASM --> CLI
    CORE --> CLI
```

### 3.1 `simcore-isa` 接口契约
- **特权级与陷入**：`PrivMode { User = 0, Supervisor = 1, Machine = 3 }`；`Trap { Exception(Exception), Interrupt(Interrupt) }`，其中 `Trap::cause_code(&self) -> u64` 对异步中断严格置位最高位（`1 << 63`）。
- **指令编解码与反汇编**：`DecodedInstr { op: Instr, raw: u32, len: u8 }`，统一支持 16 位 RVC 压缩指令（`len = 2`）透明展开为等价 `Instr` 语义，并提供 `encode_u32(&Instr) -> Result<u32, String>` 与可读 `disassemble(&DecodedInstr, pc: u64) -> String`。
- **寄存器与 CSR 表**：完整覆盖 `x0..x31` ABI 名称互转及 M/S 态核心 CSR 地址常量与状态位掩码（`STATUS_SIE/MIE/SPIE/MPIE/SPP/MPP_MASK/SUM/MXR` 等）。

### 3.2 `simcore-hw` 接口契约
- **物理地址常量**：`CLINT_BASE (0x0200_0000)`、`PLIC_BASE (0x0C00_0000)`、`UART0_BASE (0x1000_0000, IRQ=10)`、`VIRTIO0_BASE (0x1000_1000, IRQ=1)`、`DRAM_BASE (0x8000_0000)`。
- **外设与总线**：`SystemBus` 聚合 `Dram`、`Uart16550`、`Clint`、`Plic`、`VirtioBlk`（支持 Virtqueue 描述符链对 `Dram` 的扇区读写 `VIRTIO_BLK_T_IN/OUT`）与 `CacheProfiler`（含 L1-I/L1-D/L2 LRU 与 32 项 ASID-TLB），暴露无副作用 `peek_bytes` 与周期推进 `tick(cycles) -> IrqState`。
- **设备树生成**：`build_virt_dtb(dram_base, dram_size, bootargs) -> Vec<u8>` 输出合法大端序 FDT v17 二进制（魔数 `0xd00dfeed`）。

### 3.3 Web 工作台 HTTP JSON 接口契约（`simcore serve`）
- 状态与执行控制：`GET /api/state`、`POST /api/step`、`POST /api/run`、`POST /api/reset`、`POST /api/breakpoint`；
- 在线汇编与教学实验：`GET /api/labs`、`POST /api/load_lab`、`POST /api/assemble`；
- 硬件与虚存内省：`GET /api/memory?addr=...&len=...`、`GET /api/pagetable`、`POST /api/uart_rx`。

---

## 4. openEuler 适配与打包落地方案

本阶段同步完成了 `packaging/openeuler/` 目录下的三套基础设施建设：

1. **`Dockerfile.openeuler`**：基于官方 `openeuler/openeuler:24.03-lts` 构建两阶段镜像，第一阶段完成 `cargo test` 与 `cargo build --release` 验证，第二阶段配置最小权限 `simcore` 用户、集成 `perf` 工具并暴露 `:8080`（Web 工作台）与 `:1234`（GDB RSP）。
2. **`simcore.spec`**：遵循 openEuler 软件包构建规范，启用 `--offline` 无网络构建与 `%check` 自动化测试，将二进制与静态教学资源标准化部署至 `/usr/bin/simcore` 与 `/usr/share/simcore/{web,labs}`。
3. **`install_openeuler.sh`**：提供 `deps`、`build`、`install`、`rpm`、`perf-bench` 五大子命令，打通宿主机 Linux `perf stat` 硬件计数器与 SimCore 内部微架构计数器的联合剖析闭环。

---

## 5. 合规与工程质量自检记录

- [x] 已创建 `.gitignore`，显式屏蔽本地报名目录、压缩包、电子表格、参考 PDF、根目录下本地截图及所有编译产物；
- [x] 已完成 `LICENSE`（MulanPSL-2.0 / Apache-2.0）与 `LICENSE-DOCS`（CC-BY-SA 4.0）双开源协议声明，严格符合技术方案第一条第 4 款；
- [x] 已输出总体设计大纲 `OUTLINE.md`，涵盖赛题对标、三维融合架构、五阶实验矩阵、openEuler 深度适配与评分对标表；
- [x] 全量追踪文件已完成敏感信息排查，确认零个人手机号与零隐私数据泄露。
