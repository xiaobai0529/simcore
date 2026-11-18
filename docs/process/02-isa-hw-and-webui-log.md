# 开发记录二：ISA 编解码细节、QEMU-virt 外设建模与离线 Web 调试台

- **所属项目**：SimCore — 面向操作系统教学与全栈微架构剖析的 RISC-V 多核全系统模拟器
- **参赛队伍**：复旦大学 `SimCore`（`T2026102469913154`）
- **文档许可**：CC-BY-SA 4.0（详见根目录 `LICENSE-DOCS`）

---

## 1. `simcore-isa` 编解码实现与关键边界处理

### 1.1 16 位 RVC 压缩指令前端归一化

真实工具链产出的 RISC-V 内核镜像中约半数指令为 16 位压缩指令。若在执行核与流水线模型中同时维护 16 位和 32 位两套指令枚举，极易在 PC 步进（`+2` vs `+4`）和异常返回地址上出错。因此我们在 `decode(bytes)` 入口判断首半字最低两位：当 `(raw16 & 0b11) != 0b11` 时，调用 `decode_rvc` 将 Q0/Q1/Q2 象限指令无损展开为标准 `Instr` 变体，同时在 `DecodedInstr { op, raw, len }` 中保留真实字节长度 `len = 2`。

### 1.2 踩坑与约定统一：`Lui` / `Auipc` 立即数预移位与 RV64 中断最高位

在联调编解码器与汇编器前，我们重点统一了两个容易引发跨模块不一致的底层细节：
1. **`Lui` / `Auipc` 高 20 位立即数符号扩展约定**：在 RV64 中，`lui rd, 0x80000` 构造的是有符号扩展后的 `0xFFFF_FFFF_8000_0000` 而非正数 `0x0000_0000_8000_0000`。我们将 `Instr::Lui` 与 `Instr::Auipc` 的 `imm: i64` 统一定义为**已左移 12 位并完成 32->64 位符号扩展的值** `((raw & 0xffff_f000) as i32) as i64`（低 12 位恒为 0），并在 `encode_u32` 中对非零低 12 位或越界值显式报错，避免了后续地址计算截断。
2. **RV64 `mcause`/`scause` 中断位**：`Trap::cause_code` 对异步中断严格置位 bit 63（`1u64 << 63`），确保客户机内核使用 `bltz scause, irq_handler` 有符号判断时行为与硬件手册完全一致。

---

## 2. `simcore-hw` 外设与 FDT 设备树建模

### 2.1 VirtIO-MMIO v2 块设备与硬件熵源（Split Virtqueue DMA）

为了支撑真实的块设备驱动与随机数驱动实验，`virtio_blk.rs`（`0x1000_1000`, `IRQ 1`）与 `virtio_rng.rs`（`0x1000_2000`, `IRQ 2`）完整实现了 VirtIO-MMIO v2 寄存器协议：

```mermaid
flowchart LR
    DRV["Guest OS 驱动程序"] -->|"1. 填写 VirtqDesc 描述符链\n推进 Avail Ring idx"| DRAM["物理内存 DRAM"]
    DRV -->|"2. 写 QueueNotify (0x050)"| DEV["VirtIO-MMIO 控制器\n(Blk / RNG)"]
    DEV -->|"3. 解析描述符链\n扇区读写或填充确定性熵"| BACK["虚拟磁盘镜像 /\nSplitMix64 PRNG"]
    DEV -->|"4. 更新 Used Ring\n置位 InterruptStatus"| PLIC["PLIC 外部中断控制器"]
```

其中 `VirtioRng` 采用可复位的确定性 `SplitMix64` 状态机（同时提供 `+0x100` 配置空间直读窗口与 `peek_bytes` 无副作用窥探），使依赖硬件随机数的内核负载在时间旅行回退与 `DiffTest` 锁步比对下依然保持 100% 确定性可重现。

### 2.2 多核中断路由与自校验 FDT 生成器

- `Clint` 原生支持最多 8 个核心独立的 `msip[hart]` 与 `mtimecmp[hart]`；`Plic` 按标准步长支持 16 个中断上下文（每核 M 态与 S 态独立使能位、阈值及 `Claim`/`Complete` 周期）。
- `dtb.rs` 按大端序直接构建符合 FDT v17 规范（魔数 `0xd00dfeed`）的二进制设备树，自动描述多核 CPU 节点、内存区间及全部片上外设，并通过内置解析器自检头部偏移与令牌对齐。

---

## 3. 零外部依赖 Web 调试工作台（`web/`）

针对离线机房与赛场演示场景，`web/index.html`、`web/style.css` 与 `web/app.js` 不引用任何外部字体或第三方 CDN 脚本：
- 当后端 `simcore serve` 未连接或直接双击打开本地网页时，自动回退至内置演示数据模式；
- 内置交互式虚存位域拆解工具、反汇编断点点击切换、寄存器单步变更闪烁高亮及 NS16550A 交互串口终端，并通过 `node --check web/app.js` 与 DOM ID 对齐脚本检查。
