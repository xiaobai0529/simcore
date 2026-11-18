# 开发记录一：赛题需求拆解、架构权衡与底层接口设计

- **所属项目**：SimCore — 面向操作系统教学与全栈微架构剖析的 RISC-V 多核全系统模拟器
- **参赛队伍**：复旦大学 `SimCore`（`T2026102469913154`）
- **文档许可**：CC-BY-SA 4.0（详见根目录 `LICENSE-DOCS`）

---

## 1. 需求背景与问题定位

围绕华东区域赛“操作系统应用开发赛道 — 方向（1）：基于 openEuler 等开源操作系统开发系统模拟器工具”的赛题要求，我们在项目立项阶段梳理了本科操作系统与体系结构实验中的三个典型痛点：

1. **特权级与分页开启时的“黑盒盲区”**：在传统全系统模拟器中调试 `satp` 页表切换或 `mret`/`sret` 降权时，一旦页表项权限或虚拟地址映射有误，往往直接表现为连环异常死循环，缺乏非侵入式的页表树实时查看与逆向单步回退手段。
2. **微架构性能代价缺乏直观反馈**：课堂讲授的 TLB 按 ASID 刷新、多核自旋锁伪共享（False Sharing）、乱序寄存器重命名与硬件预取在功能模拟器中没有量化计数支撑。
3. **交叉编译环境配置繁琐**：如果模拟器原生内置支持裸机 MMIO/CSR 原语的系统级 C 子集编译器（SysC）与双遍汇编器，就能在无交叉工具链的机房或浏览器中开箱即用。

---

## 2. 关键架构权衡（Design Trade-offs）

### 2.1 目标平台：兼容 QEMU `virt` 的 `RV64IMAC + RVA23 + Sv39/Sv48`

我们选择对齐工业界通用的 QEMU `virt` 物理内存映射（`0x8000_0000` DRAM、`0x1000_0000` NS16550A UART、`0x0200_0000` CLINT、`0x0C00_0000` PLIC、`0x1000_1000` VirtIO-Blk、`0x1000_2000` VirtIO-RNG、`0x0010_1000` Goldfish RTC），同时支持 16 位 RVC 压缩指令与 `ELF64` 加载。这样既能无缝运行自编教学实验，也能加载标准交叉工具链编译的测试内核。

### 2.2 纯标准库零第三方依赖（Zero External Crates）

全工作空间所有 Rust Crate 均启用 `#![forbid(unsafe_code)]`，且 `Cargo.toml` 的第三方外部依赖保持为零（全部基于 `std` 手写实现编解码、ELF64、FDT 设备树、HTTP/1.1 服务、GDB RSP 协议与 SVG 绘图）。这一取舍带来了两个直接收益：
1. **适配 openEuler 离线 RPM 打包**：在断网隔离的 `rpmbuild --offline` 构建沙箱中无需制作庞大的第三方 vendor 源码包即可数秒内完成编译；
2. **全链路白盒可控**：没有外部过程宏或黑盒库遮蔽底层状态转换，便于代码审查与问题定位。

### 2.3 架构访存与无副作用调试窥探分离

在设计 `SystemBus` 接口时，我们明确拆分了两套读取路径：
- `read_u8/16/32/64`：供处理器正常取指与访存使用，会正常弹出 UART 接收 FIFO、触发 PLIC Claim 状态转换并更新 L1/L2 Cache 命中统计；
- `peek_bytes`：供 Web 调试台、TUI 内存面板与页表扫描器调用，保证纯只读无副作用，彻底避免“打开调试面板刷新内存就吞掉串口输入字符或干扰缓存命中率”的经典问题。

---

## 3. 模块依赖拓扑

```mermaid
flowchart LR
    ISA["simcore-isa\nRV64IMAC + B + Zicond\n编解码与反汇编"] --> HW["simcore-hw\nSystemBus | 外设模型\nCache/TLB | FDT 生成"]
    ISA --> ASM["simcore-asm\n双遍汇编器 | ELF64"]
    ISA --> CORE["simcore-core\n多核 SMP | SimSBI\nSv39/Sv48 | SoftTLB"]
    COMP["simcore-compiler\nSysC 前端与 TAC IR\n-O0..-O3 优化后端"] --> CLI["simcore-cli\nCLI | Web 服务 | TUI | GDB"]
    PIPE["simcore-pipeline\n顺序/超标量/乱序时序\n分支预测 | 多核 MESI"] --> CLI
    TRACE["simcore-trace\n4KB 脏页逆向调试\nSVG 火焰图 | 故障注入"] --> CLI
    FRONT["simcore-frontier\nTAGE | RPT | Roofline\nDiffTest | SimProbe"] --> CLI
    HW --> CORE
    ASM --> CLI
    CORE --> CLI
```

同时我们在版本库初始化时即配置了严格的 `.gitignore` 规则，隔离本地参考资料与构建产物，并按赛事技术方案确立了源码 `MulanPSL-2.0 / Apache-2.0` 与文档 `CC-BY-SA 4.0` 的双开源许可结构。
