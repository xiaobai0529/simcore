# 阶段二至三过程记录：ISA 编解码基座、QEMU-virt 硬件外设总线与可视化工作台实现

- **阶段编号**：Stage 02 – Stage 03
- **所属项目**：SimCore — 面向操作系统教学与全栈系统剖析的 RISC-V 多核全系统模拟器
- **参赛队伍**：复旦大学 `SimCore`（`T2026102469913154`）
- **文档许可**：CC-BY-SA 4.0（详见根目录 `LICENSE-DOCS`）

---

## 1. 阶段研发概述

在冻结顶层架构契约后，研发进入底层核心基础设施攻坚阶段。本阶段完成了三大基础子系统的独立研发与交叉验证：

1. **`crates/simcore-isa`**：零外部依赖、`#![forbid(unsafe_code)]` 的完整 `RV64IMAC + Zicsr + Zifencei + Privileged` 指令集架构定义、16/32 位统一解码器、32 位指令编码器与可读反汇编器；
2. **`crates/simcore-hw`**：兼容 QEMU `virt` 物理地址布局并原生支持多核 SMP（`1..=8` Harts）的系统总线、五大核心外设（DRAM、NS16550A UART、CLINT、PLIC、VirtIO-MMIO v2 块设备）、大端序 FDT `.dtb` 生成器与多级 Cache/ASID-TLB 微架构剖析器；
3. **`web/`（SimCore Studio）**：100% 零外部 CDN 依赖的浏览器端全系统调试与 OS 语义内省驾驶舱，支持实时后端联调与断网离线演示双模式平滑切换。

---

## 2. 指令集架构层（`simcore-isa`）核心技术细节

### 2.1 RV64C 16 位压缩指令透明展开与变长解码

真实 RISC-V 工具链（`rustc` / `gcc` 默认开启 C 扩展）编译出的操作系统内核中，约有 40%–55% 的指令为 16 位压缩指令（RVC）。若在处理器执行引擎中分别维护 32 位与 16 位两套执行逻辑，不仅代码冗余，更容易在 PC 自增步长（`+2` vs `+4`）与异常返回地址计算上引入隐蔽缺陷。

为此，`simcore-isa::decode` 采用了**前端透明归一化架构**：
- 取指字节流首先检查首半字最低两位 `(raw16 & 0b11)`：若不为 `0b11`，则判定为 16 位压缩指令（`len = 2`），进入 `decode_rvc(raw16)` 按 Quadrant 0 / Quadrant 1 / Quadrant 2 解码并零损映射为标准 `Instr` 枚举变体（例如将 `c.ldsp rd, uimm(x2)` 归一化为 `Instr::Ld { rd, rs1: 2, offset }`，将 `c.jalr rs1` 归一化为 `Instr::Jalr { rd: 1, rs1, offset: 0 }`）；
- 保留原始机器码与真实字节长度于 `DecodedInstr { op, raw, len }` 中，既保证了执行核心算术逻辑的极简统一，又使反汇编器与单步 PC 步进能够精确还原 2 字节指令边界。

### 2.2 关键边界条件处理

1. **高 20 位立即数预移位约定**：对于 `Lui` 与 `Auipc`，解码阶段统一按 `((raw & 0xffff_f000) as i32) as i64` 完成 32 位到 64 位的符号扩展（低 12 位恒为 0），编码阶段 `encode_u32` 严格校验低 12 位为零且高 32 位符合 32 位有符号扩展范围，彻底杜绝 RV64 下 `0x8000_0000` 物理基址加载时的符号扩展截断错误。
2. **RV64 异步中断原因码最高位规范**：在 `Trap::cause_code(&self) -> u64` 中，异步中断严格或上 `TRAP_INTERRUPT_BIT = 1u64 << 63`（而非 RV32 的 `1 << 31`），确保客户机 S/M 态 Trap Handler 通过判断 `scause < 0`（有符号比较）分支中断与异常时完全符合 RISC-V 特权架构手册。
3. **原子扩展（RV64A）完整性**：完整覆盖 32 位（`.w`）与 64 位（`.d`）的 `lr`/`sc` 及全部 9 类 `amo*`（`amoswap`、`amoadd`、`amoxor`、`amoand`、`amoor`、`amomin`、`amomax`、`amominu`、`amomaxu`），并保留 `aq`/`rl` 内存序标志位供多核一致性模块使用。

---

## 3. 系统总线与外设层（`simcore-hw`）工程实现

### 3.1 架构访存与无副作用调试窥探分离

在带图形界面的全系统模拟器中，一个经典工程陷阱是：**前端调试器周期性读取内存视图或设备地址时，意外消费了 UART 接收缓冲区字节、清除了中断挂起位或污染了 L1/L2 Cache 命中率统计**。

`simcore-hw` 在总线接口层面强制实施了读写分离：
- **CPU 架构执行通路**（`SystemBus::read_u8/16/32/64` 与 `write_u8/16/32/64`）：携带 `BusAccessKind { Fetch, Load, Store }` 标签，对 `DRAM` 区间的访问自动驱动 `CacheProfiler`（L1-I / L1-D -> Unified L2），对 MMIO 区间的访问触发真实硬件寄存器状态机副作用；
- **调试与内省只读通路**（`SystemBus::peek_bytes` 与 `Uart16550::peek_reg`）：仅供 Web 内存检视器、反汇编窗口与 Sv39 页表静态扫描器调用，保证 100% 零状态变更与零计数器扰动。

### 3.2 VirtIO-MMIO v2 块设备与 Virtqueue 描述符链引擎

为支撑高阶块设备驱动教学实验（Lab 5），`virtio_blk.rs` 完整实现了符合 VirtIO 1.1 规范的现代（`Version = 2`）MMIO 块设备：

```mermaid
flowchart LR
    DRV["Guest OS 块设备驱动"] -->|"1. 填充三段式 VirtqDesc\n(Header -> Sector Buf -> Status)"| DRAM["物理内存 DRAM\n(Avail Ring idx++)"]
    DRV -->|"2. MMIO 写 QueueNotify (0x050)"| VBLK["VirtioBlk 控制器\n(0x1000_1000)"]
    VBLK -->|"3. 解析描述符链\n执行扇区 DMA 读/写"| DISK["内存虚拟磁盘镜像\n(512B 扇区粒度)"]
    VBLK -->|"4. 写回状态字节 VIRTIO_BLK_S_OK (0)\n更新 Used Ring 并拉高 IRQ 1"| PLIC["PLIC 外部中断控制器\n(通知 S/M 态 Context)"]
```

当客户机向 `VIRTIO0_BASE + 0x050`（`QueueNotify`）写入队列号时，`SystemBus` 自动触发 `virtio_blk.process_queues(&mut self.dram)`：遍历 `Avail Ring` 新增索引，沿着 `VRING_DESC_F_NEXT` 链式读取 16 字节请求头（`type: IN/OUT`, `sector`）、扇区数据缓冲区物理地址及末尾 1 字节状态位地址，完成物理内存与磁盘扇区间的数据搬移后写回 `Used Ring` 并置位 `InterruptStatus`，驱动 PLIC `IRQ 1` 外部中断链路。

### 3.3 多核兼容 CLINT / PLIC 与 FDT 设备树二进制构建

- **多核中断基础设施**：`Clint` 支持最多 8 个 Hart 独立的软件中断寄存器 `msip[0..8]`（用于多核核间中断 IPI）与比较寄存器 `mtimecmp[0..8]`；`Plic` 按标准 `virt` 步长布局支持 16 个中断上下文（Hart `h` 对应 Context `2*h` 机器态与 `2*h+1` 监管态），完整实现优先级仲裁、阈值过滤及 `Claim` / `Complete` 握手生命周期。
- **自校验 FDT 生成器（`dtb.rs`）**：不依赖外部 `dtc` 命令行工具，直接按大端序生成包含头部（魔数 `0xd00dfeed`, version 17）、内存保留块、结构块（`FDT_BEGIN_NODE` / `FDT_PROP` / `FDT_END_NODE` 4 字节对齐填充）与字符串表去重池的 `.dtb` 二进制字节流，并提供 `build_virt_dtb_smp` 以描述多核 CPU 拓扑。

### 3.4 多级组相联 Cache 与选择性刷新 TLB 剖析模型

`cache.rs` 实现了参数可配置的 `L1-I`、`L1-D` 与统一 `L2` 组相联真 LRU 缓存模型（追踪 `accesses`、`hits`、`misses`、`evictions`、`writebacks`），并配套实现了 32 项全相联 LRU `TlbProfiler`，支持全局刷新（`sfence.vma zero, zero`）与按虚拟页号或地址空间标识的选择性刷新（`flush_selective(vpn, asid)`），为量化分析 OS 进程切换开销提供了精确数据源。

---

## 4. 离线自包含可视化工作台（`web/` SimCore Studio）设计

围绕赛场现场演示与高校机房内网实验环境需求，`web/` 前端严格遵循**零外部依赖、高信息密度、即时视觉反馈**三大设计原则：

1. **全离线可用性保障**：`web/index.html`、`web/style.css` 与 `web/app.js` 不包含任何外部字体、图标库或第三方 CDN 链接；当检测到后端 `/api/state` 未启动或通过本地文件系统直接打开时，自动切换至内置样例状态机并显示“离线演示模式”徽标，确保任何场景下界面立即可交互。
2. **面向 OS 教学的核心视图布局**：
   - **顶部控制栏**：集成实验选择器、单步（`Step` / `Step×10`）、连续运行、自动步进速率滑块、系统复位及深色/浅色主题切换；
   - **左栏（代码与在线编译区）**：反汇编列表支持行首点击增删硬件断点（`●`）与当前 `PC` 高亮跟随；在线汇编标签页支持直接在浏览器编写/修改 RV64 内核源码并热加载至 `0x8000_0000`，汇编出错时即时展示行号级诊断横幅；
   - **中栏（虚存、物理内存与异常时间轴）**：内置交互式 **Sv39 64 位虚拟地址位域拆解计算器**（实时切分 `VPN[2][38:30]`、`VPN[1][29:21]`、`VPN[0][20:12]` 与 `Offset[11:0]` 并匹配当前页表映射项权限 `D/A/G/U/X/W/R/V`）、支持快捷跳转（`DRAM` / `UART` / `sp` / `pc`）的物理内存 Hex+ASCII 检视器，以及记录异常/系统调用全生命周期的 Trap 追踪表；
   - **右栏（寄存器、串口终端与微架构仪表盘）**：32 个通用寄存器与关键特权 CSR 在单步执行发生数值变化时触发高亮闪烁；下方集成复古绿/琥珀色 **NS16550A 交互串口终端**与 **L1-I / L1-D / L2 / Sv39 TLB 命中率及 M/S/U 特权级周期分布图**。

---

## 5. 阶段验证汇总

| 验证项 | 验证手段 | 结果 |
| :--- | :--- | :--- |
| `simcore-isa` 单元与文档测试 | `cargo test --manifest-path crates/simcore-isa/Cargo.toml` | **31 / 31 通过**（0 警告，0 外部依赖） |
| `simcore-hw` 外设、DTB 与 Cache 测试 | `cargo test --manifest-path crates/simcore-hw/Cargo.toml` | **28 / 28 通过**（0 警告，0 外部依赖） |
| `web/` 语法、离线隔离与 DOM 契约校验 | `node --check web/app.js` 及外部 URL 扫描 | **0 语法错误**，0 外部 URL，109 个 DOM 节点绑定完备 |
