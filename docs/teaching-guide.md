# SimCore 十一阶贯通式操作系统与计算机系统实验教学指导书

> **适用课程**：《操作系统原理与实验》《计算机体系结构》《编译原理与系统实践》《计算机系统基础（ICS）》  
> **开发高校与团队**：复旦大学 `SimCore` 团队（`T2026102469913154`）  
> **文档许可**：`CC-BY-SA 4.0`

---

## 目录

1. [实验教学设计理念：破解传统系统实验三大痛点](#1-实验教学设计理念破解传统系统实验三大痛点)
2. [十一阶递进式实验课程体系总览与学时规划](#2-十一阶递进式实验课程体系总览与学时规划)
3. [实验环境准备与通用实验工具链指南](#3-实验环境准备与通用实验工具链指南)
4. [Lab 1：裸机启动与 NS16550A 串口驱动 (`lab1_hello_uart`)](#4-lab-1裸机启动与-ns16550a-串口驱动-lab1_hello_uart)
5. [Lab 2：M/S 特权级切换、异常委托与 CLINT 时钟中断 (`lab2_trap_timer`)](#5-lab-2ms-特权级切换异常委托与-clint-时钟中断-lab2_trap_timer)
6. [Lab 3：Sv39 三级页表构建与高半核虚拟内存激活 (`lab3_sv39_paging`)](#6-lab-3sv39-三级页表构建与高半核虚拟内存激活-lab3_sv39_paging)
7. [Lab 4：SimOS 多任务进程调度器与系统调用网关 (`lab4_preempt_sched`)](#7-lab-4simos-多任务进程调度器与系统调用网关-lab4_preempt_sched)
8. [Lab 5：VirtIO-MMIO v2 块设备驱动与描述符链 DMA (`lab5_virtio_blk`)](#8-lab-5virtio-mmio-v2-块设备驱动与描述符链-dma-lab5_virtio_blk)
9. [Lab 6：双核 SMP 协同唤醒与 RV64A 原子自旋锁同步 (`lab6_smp_spinlock`)](#9-lab-6双核-smp-协同唤醒与-rv64a-原子自旋锁同步-lab6_smp_spinlock)
10. [Lab 7：分支预测准确率与 L1-D 缓存局部性微架构剖析 (`lab7_branch_locality`)](#10-lab-7分支预测准确率与-l1-d-缓存局部性微架构剖析-lab7_branch_locality)
11. [Lab 8：SysC 优化编译器内核诊断终端与交叉编译剖析 (`lab8_sysc_shell`)](#11-lab-8sysc-优化编译器内核诊断终端与交叉编译剖析-lab8_sysc_shell)
12. [Lab 9：RVA23 位操作/条件选择扩展与 Sstc 零陷入定时器 (`lab9_rva23_sstc`)](#12-lab-9rva23-位操作条件选择扩展与-sstc-零陷入定时器-lab9_rva23_sstc)
13. [Lab 10：Sv39 按需调页与写时复制 (CoW) 缺页异常恢复 (`lab10_cow_demand_paging`)](#13-lab-10sv39-按需调页与写时复制-cow-缺页异常恢复-lab10_cow_demand_paging)
14. [Lab 11：Sv48 四级页表虚存、Zbs 位图页框分配与 VirtIO-RNG 熵源 (`lab11_sv48_virtio_rng`)](#14-lab-11sv48-四级页表虚存zbs-位图页框分配与-virtio-rng-熵源-lab11_sv48_virtio_rng)
15. [教师自动化评测、差分防作弊与高阶拓展方案](#15-教师自动化评测差分防作弊与高阶拓展方案)
16. [学生常见内核缺陷排障实战图谱（Time-Travel + TUI + GDB RSP）](#16-学生常见内核缺陷排障实战图谱time-travel--tui--gdb-rsp)
17. [实验成绩量化评分矩阵与多课程衔接建议](#17-实验成绩量化评分矩阵与多课程衔接建议)

---

## 1. 实验教学设计理念：破解传统系统实验三大痛点

在高校计算机系统能力培养改革中，教师与学生在开展操作系统内核及底层体系结构实验时普遍遭遇三大结构性痛点：

1. **QEMU 的“全系统黑盒困境”**：QEMU 虽能高速引导完整内核，但动态二进制翻译（TCG）隐藏了硬件三级页表遍历、TLB 刷新、流水线冒险与多核缓存一致性状态。学生在编写 `satp` 切换代码时一旦遗漏恒等映射触发连环指令页故障（Double Trap Loop），往往只能面对“终端黑屏死机”束手无策，无法回看故障发生前一瞬的寄存器与页表状态。
2. **Ripes 等图形化工具的“用户态天花板”**：经典图形化流水线模拟器直观展示了 `IF/ID/EX/MEM/WB` 五级推进，但仅实现了单核无特权级用户态子集——没有 `M/S/U` 特权切换、没有 `CLINT/PLIC/VirtIO` 真实外设中断、没有 `Sv39` 硬件 MMU、更不支持多核 `SMP` 与原子锁同步，无法承载真正的操作系统课程实验。
3. **跨课程工具链割裂与环境配置沉重**：编译课写出的玩具编译器无法生成在真实裸机/OS 上运行的固件；体系结构课讲授的分支预测与缓存一致性无法在 OS 自旋锁上实地观测；学生在 Windows / Linux / openEuler 不同宿主机上安装 `riscv64-unknown-elf-gcc` 与 QEMU 版本差异频发，耗费大量排障精力。

**SimCore 的白盒全栈教学解法**：
- **向下打通微架构**：将多核全系统特权引擎（`M/S/U` + `SimSBI` + `Sv39` + `VirtIO`）与超标量流水线、`TAGE` 分支预测、`RPT` 预取、`SMP MESI` 一致性融为一体；
- **向上内嵌编译链**：自带零依赖 `SysC` 优化交叉编译器与双遍 RV64IMAC 汇编器，打开浏览器即可编写高级语言/汇编内核并对比优化前后的 `TAC IR`；
- **向后赋予时间旅行**：内置 4KB 脏页写时差分快照，学生遇到任何 Page Fault 或死锁均可点击 **`⏪ 回退至上次Trap`** 瞬间回到崩溃前一条指令，把“盲猜排障”转化为“确定性因果溯源”。

---

## 2. 十一阶递进式实验课程体系总览与学时规划

```mermaid
flowchart TB
    subgraph MOD1["第一模块：裸机基座、特权中断与虚拟内存 (第 1-5 周)"]
        L1["Lab 1: 裸机启动与 NS16550A 串口\n(栈帧 ABI + MMIO 轮询 + SimSBI 关机)"]
        L2["Lab 2: M/S 特权委托与 CLINT 时钟\n(medeleg/mideleg + mtimecmp + 跨级 ecall)"]
        L3["Lab 3: Sv39 三级页表与高半核激活\n(恒等与高半核双映射 + satp + sfence.vma)"]
        L1 --> L2 --> L3
    end

    subgraph MOD2["第二模块：微内核进程调度、块存储与多核同步 (第 6-10 周)"]
        L4["Lab 4: SimOS 多任务抢占调度器\n(136B PCB + swtch + TrapFrame + 系统调用)"]
        L5["Lab 5: VirtIO-MMIO v2 块设备 DMA\n(状态握手 + Split Virtqueue 三段描述符链)"]
        L6["Lab 6: 双核 SMP 唤醒与原子自旋锁\n(SBI HSM + amoswap.aq/rl + MESI 乒乓剖析)"]
        L3 --> L4 --> L5 --> L6
    end

    subgraph MOD3["第三模块：乱序微架构、RVA23 系统编译与 Sv39/Sv48 高级虚存 (第 11-16 周)"]
        L7["Lab 7: 分支相关性与缓存局部性剖析\n(LFSR + Stride-64B + TAGE/RPT/Roofline)"]
        L8["Lab 8: SysC -O3 优化编译内核诊断终端\n(-O0..-O3 CSE/Zba/Zicond + 4-Wide OoO)"]
        L9["Lab 9: RVA23 扩展与 Sstc 零陷入定时器\n(Zba/Zbb/Zicond + stimecmp 0 M-Trap)"]
        L10["Lab 10: Sv39 按需调页与写时复制 CoW\n(LoadPF=13 惰性零页 + StorePF=15 分裂)"]
        L11["Lab 11: Sv48 四级页表与 VirtIO-RNG\n(Zbs 位图分配 + MODE=9 高虚址 + 熵源)"]
        L6 --> L7 --> L8 --> L9 --> L10 --> L11
    end
```

### 十一阶实验教学参数与核心能力映射表

| 阶次 | 实验目录 (`labs/*`) | 建议学时 | 所需核数 | 周期上限 | 支撑课程模块 | 核心能力培养产出 |
| :---: | :--- | :---: | :---: | :---: | :--- | :--- |
| **Lab 1** | [`lab1_hello_uart`](../labs/lab1_hello_uart) | 2 学时 | 1 Hart | `50,000` | ICS / 设备驱动基础 | 掌握物理内存布局、栈初始化与串口 `LSR/THR` 轮询协议 |
| **Lab 2** | [`lab2_trap_timer`](../labs/lab2_trap_timer) | 4 学时 | 1 Hart | `100,000` | OS 中断与特权架构 | 掌握 `M/S/U` 降权返回、异常/中断委托与 `CLINT` 周期时钟编程 |
| **Lab 3** | [`lab3_sv39_paging`](../labs/lab3_sv39_paging) | 4 学时 | 1 Hart | `120,000` | OS 虚拟内存基础 | 独立构建三级 4KB 页表，理解过渡期恒等映射与高半核虚址跳变 |
| **Lab 4** | [`lab4_preempt_sched`](../labs/lab4_preempt_sched) | 6 学时 | 1 Hart | `250,000` | OS 进程与系统调用 | 实现完整微内核 `PCB`、`sscratch` 双栈切换、`swtch` 与抢占轮转 |
| **Lab 5** | [`lab5_virtio_blk`](../labs/lab5_virtio_blk) | 4 学时 | 1 Hart | `150,000` | OS 文件与存储 I/O | 掌握工业标准 `VirtIO-MMIO v2` 协议与三段式描述符链 DMA 校验 |
| **Lab 6** | [`lab6_smp_spinlock`](../labs/lab6_smp_spinlock) | 4 学时 | **2 Harts** | `200,000` | 多核 OS × 缓存一致性 | 掌握 `SBI HSM` 多核唤醒、`RV64A` 获取释放自旋锁与 `MESI` 观测 |
| **Lab 7** | [`lab7_branch_locality`](../labs/lab7_branch_locality) | 4 学时 | 1 Hart | `200,000` | 计算机体系结构高阶 | 定量剖析 `TAGE` MPKI、`RPT` 硬件预取与 `Berkeley Roofline` 屋顶图 |
| **Lab 8** | [`lab8_sysc_shell`](../labs/lab8_sysc_shell) | 4 学时 | 1 Hart | `120,000` | 编译原理 × 乱序核 | 用高级语言编写诊断内核，透视 `-O0..-O3 (RVA23)` 与 `4-Wide OoO` |
| **Lab 9** | [`lab9_rva23_sstc`](../labs/lab9_rva23_sstc) | 4 学时 | 1 Hart | `120,000` | 现代 RVA23 × 特权时钟 | 掌握 `Zba/Zbb/Zicond` 无分支指令与 `Sstc` 零 M 态陷入定时器编程 |
| **Lab 10** | [`lab10_cow_demand_paging`](../labs/lab10_cow_demand_paging) | 6 学时 | 1 Hart | `180,000` | OS 高级虚存管理 | 实现惰性堆按需调页（`LoadPF=13`）与 `fork` 写时复制（`StorePF=15`） |
| **Lab 11** | [`lab11_sv48_virtio_rng`](../labs/lab11_sv48_virtio_rng) | 4 学时 | 1 Hart | `150,000` | 服务器虚存 / 硬件熵源 | 掌握 `Sv48` 四级页表（`MODE=9`）、`Zbs` 位图页框管理与 `VirtIO-RNG` 采样 |

---

## 3. 实验环境准备与通用实验工具链指南

所有十一阶实验均内置于仓库 [`labs/`](../labs) 目录与 `simcore` 二进制中，无需安装外部交叉编译器即可在浏览器或纯 SSH 终端启动：

```bash
# 1. 编译 SimCore 工作空间
cargo build --workspace --release

# 2. 查看全部 11 个内置实验清单
./target/release/simcore lab --list

# 3. 单独验证某一实验（例如 Lab 11），并同时开启 DiffTest 黄金锁步校验
./target/release/simcore lab lab11_sv48_virtio_rng --difftest

# 4. 方式 A：启动浏览器可视化实验台 SimCore Studio
./target/release/simcore serve --addr 127.0.0.1:8080 --lab lab10_cow_demand_paging

# 5. 方式 B：在无图形界面的 openEuler SSH 终端直接启动多窗格 ANSI 交互座舱
./target/release/simcore tui lab11_sv48_virtio_rng
```

打开浏览器访问 `http://127.0.0.1:8080`，学生可在左侧选择 **Lab 1 .. Lab 11**、在线编辑汇编或 `SysC` 源码，在顶部控制栏执行 **单步 (`Step`) / 连续运行 (`Run`) / 时间旅行倒退 (`Step Back`) / 多核切换 (`Hart 0..N`)**，并在中央与右侧面板同步观测寄存器、反汇编、UART 终端、`Sv39/Sv48` 页表、流水线瀑布图与火焰图。

---

## 4. Lab 1：裸机启动与 NS16550A 串口驱动 (`lab1_hello_uart`)

### 4.1 实验学习目标
1. 理解 64 位 RISC-V 处理器上电复位后的初始硬件状态（`PC = 0x8000_0000`、`Priv = Machine`、中断关闭、通用寄存器清零）。
2. 掌握 `.bss` 段内核启动栈空间的分配、栈指针 `sp` 初始化以及 RISC-V 函数调用保存约定（`ra` / 被调用者保存寄存器 `s0..s11`）。
3. 掌握内存映射 I/O（MMIO）机制与工业标准 **NS16550A UART** 串口控制器轮询发送与关机退出流程。

### 4.2 理论背景与软硬件交互关键点
在无操作系统的裸机环境下，CPU 通过物理地址直接读写外设寄存器：
- **UART0 基址 `0x1000_0000`**：初始化阶段向 `IER (+1)` 写 `0x00` 关闭中断、向 `LCR (+3)` 写 `0x03` 设为 `8N1` 字符帧、向 `FCR (+2)` 写 `0x07` 启用并清空收发 FIFO；
- **轮询流控协议**：每次向 `THR (+0)` 写入待发送字节前，必须读取 `LSR (+5)` 并检查第 5 位 `THRE (0x20)` 是否为 `1`，防止在真实硬件高速 CPU 下覆盖尚未移出的串口数据；
- **受控关机协议**：打印完成后，设置 `a7 = 0x53525354 ("SRST")`、`a6 = 0`、`a0 = 0`、`a1 = 0` 执行 `ecall` 调用内置 `SimSBI` 系统复位扩展干净停机。

### 4.3 `SimCore Studio` 白盒观测与实操步骤
1. 在 `SimCore Studio` 顶部下拉菜单加载 `Lab 1: 裸机启动与 NS16550A 串口驱动`；
2. 点击 **单步执行** 观察首条 `la sp, boot_stack_top`（双遍汇编器自动展开为 `auipc + addi`）如何将 `sp (x2)` 指向 `.bss` 栈顶；
3. 在 `uart_putc` 的 `sb a0, 0(t0)` 指令处点击左侧行号设置 **硬件 PC 断点**，点击 **运行**，观察右侧 **UART0 控制台** 逐字符浮现输出，同时在内存查看器输入 `0x10000000` 对比无副作用读取的串口状态寄存器。

### 4.4 自动评测准则与拓展思考
- **自动评分判定**：在 `50,000` 周期内正常停机（`exit_code == 0`），且 UART 输出精确包含 `[PASS] Lab1: Hello UART16550A from SimCore!`。
- **拓展练习**：在 `SimCore Studio` 的 UART 输入框发送字符串，编写 `uart_getc` 轮询 `LSR bit 0 (0x01)` 读取 `RBR (+0)` 并实现大小写转换回显。

---

## 5. Lab 2：M/S 特权级切换、异常委托与 CLINT 时钟中断 (`lab2_trap_timer`)

### 5.1 实验学习目标
1. 掌握 RISC-V `Machine (M)`、`Supervisor (S)`、`User (U)` 三级特权隔离机制与 `mret` / `sret` 降权返回指令语义。
2. 理解 `medeleg` 与 `mideleg` 异常/中断委托寄存器的路由作用，掌握 `mscratch` 寄存器在 M 态中断入口无损保存上下文的技巧。
3. 掌握核内中断器 **CLINT (`0x0200_0000`)** 的 `mtime`（`+0xBFF8`）与 `mtimecmp`（`+0x4000`）周期性定时器编程方法。

### 5.2 理论背景与软硬件交互关键点
RISC-V 规范中，CLINT 硬件定时器直连 M 态定时器中断位 `mip.MTIP (bit 7)`。现代操作系统内核（如 Linux / rCore）运行在 S 态，通常采用两种方式处理时钟：
1. **M 态中继转发模式**：CLINT 到期触发 M 态中断（`mcause = 0x8000_0000_0000_0007`），M 态陷阱向量更新下一次 `mtimecmp = mtime + delta` 以撤销硬件 `MTIP` 电平，同时置位 `mip.SSIP`（委托给 S 态的软中断）或通过 `SimSBI TIME` 接口重装定时；
2. **跨特权级系统调用**：配置 `medeleg` 将 `EnvCallFromU (bit 8)` 委托至 S 态处理（`stvec`），而 S 态发出的 `ecall`（`bit 9` 未委托）陷入 M 态或 `SimSBI`。注意同步异常返回前必须手动执行 `sepc = sepc + 4`（或根据压缩指令长度 `+2`）跳过 `ecall` 本身，而异步时钟中断返回必须原样恢复 `epc` 重新执行被抢占指令。

### 5.3 `SimCore Studio` 白盒观测与实操步骤
1. 加载 `Lab 2` 并点击 **运行**，在右侧 **Trap 生命周期日志面板** 观察 3 次时钟中断（`is_interrupt = true, bit 63 = 1`）与同步 `ecall` 异常交替出现的完整轨迹；
2. 点击顶部 **`回退至上次Trap`** 按钮，模拟器借助 4KB 脏页快照停在最近一次陷阱触发前最后一条指令，此时逐步点击 **单步**，观察硬件在单拍内同时完成：`mepc/sepc <- pc`、`mcause/scause <- cause`、`MPIE <- MIE`、`MIE <- 0`、`PrivMode` 跃迁与 `PC <- mtvec/stvec`。

### 5.4 自动评测准则与拓展思考
- **自动评分判定**：`100,000` 周期内完成 3 次时钟中断响应与 U->S / S->M 跨级 `ecall` 往返，输出 `[PASS] Lab2: Timer IRQ x3 & Trap Delegation Verified!` 且 `exit_code == 0`。
- **拓展练习**：尝试将 `mtvec` 最低两位改为 `0b01`（Vectored 向量中断模式），构建按 `BASE + 4 * cause` 排布的硬件跳转向量表。

---

## 6. Lab 3：Sv39 三级页表构建与高半核虚拟内存激活 (`lab3_sv39_paging`)

### 6.1 实验学习目标
1. 熟练掌握 **Sv39** 虚拟地址三段 9 位页表索引（`VPN[2] / VPN[1] / VPN[0]`）与 12 位页内偏移的手工计算与编程构造。
2. 深刻理解内核开启分页瞬间的经典工程定律——**为何在跳转至高半核虚拟地址前，必须同时保留低地址恒等映射（Identity Mapping）**。
3. 掌握 `satp` 寄存器（`MODE = 8`）写入与 `sfence.vma` 刷新地址转换快表（TLB）及译码缓存的硬件同步要求。

### 6.2 理论背景与软硬件交互关键点
`Lab 3` 在 `.bss` 段静态分配 4KiB 对齐的三级页表页（`pt_root`、`pt_l1_mmio`、`pt_l0_mmio`、`pt_l1_dram`、`pt_l0_dram`），首先从 M 态通过 `mret` 降权进入 S 态（因为 M 态在非 `MPRV` 下绕过 `satp` 分页），随后建立三组核心映射：

| 虚拟地址区间 (Canonical VA) | `VPN[2]` | `VPN[1]` | `VPN[0]` | 目标物理地址 (PA) | 页表项权限标志 (`DAGUXWRV`) | 映射用途 |
| :--- | :---: | :---: | :---: | :--- | :---: | :--- |
| `0x0000_0000_1000_0000` | `0` | `128` | `0` | `0x1000_0000` | `0xC7` (`DA---WRV`) | S 态开启分页后继续访问 `UART0` |
| `0x0000_0000_8000_0000` | `2` | `0` | `0..63` | `0x8000_0000` | `0xCF` (`DA--XWRV`) | **过渡期低地址恒等映射**（支撑 `csrw satp` 后下一条顺序取指） |
| `0xFFFF_FFC0_8000_0000` | `258` | `0` | `0..63` | `0x8000_0000` | `0xCF` (`DA--XWRV`) | **高半核虚拟地址别名**（共享 `pt_l1_dram` 子树） |

当执行 `csrw satp, t0` 紧接着执行 `sfence.vma` 时，当前 `PC` 仍处于 `0x8000_00xx`；由于 `pt_root[2]` 提供了恒等映射，CPU 得以顺利取出后续 `li t0, HIGH_VA_DELTA; la t1, high_va_entry; add t1, t1, t0; jr t1` 指令序列，跳转进入 `0xFFFF_FFC0_8000_xxxx` 高端内核空间运行。

### 6.3 `SimCore Studio` 白盒观测与实操步骤
1. 加载 `Lab 3`，在 `s_paging_setup` 中的 `csrw satp` 处设置断点并运行至此处：此时右侧 **Sv39 页表透视面板** 显示 `Mode: Bare`；
2. 单步跨过 `csrw satp` 与 `sfence.vma`：页表面板自动刷新为 `Mode: Sv39`，无副作用重构器列出合并后的 3 条映射区间（`4 KiB` UART0 + 两段 `256 KiB` 低/高内核空间）；
3. 在 **Sv39 虚拟地址位域拆解计算器** 中输入当前高半核 `PC`（如 `0xFFFFFFC080000110`），实时查看高 25 位全 `1` 符号扩展校验、`VPN[2]=258`、`VPN[1]=0`、`VPN[0]=0` 及 `Offset=0x110` 的硬件拆解图。

### 6.4 自动评测准则与拓展思考
- **自动评分判定**：成功在 `0xFFFF_FFC0_8000_xxxx` 高虚拟地址取指并读写数据，输出 `[PASS] Lab3: Sv39 3-Level Page Table & High-VA Jump Verified!`。
- **排障体验实验**：故意注释掉 `pt_root[2]` 恒等映射后在线汇编运行，观察立即触发的 `InstructionPageFault (scause=12, stval=0x8000xxxx)`，再用 **`⏪ 倒退1步`** 直观验证故障机理。

---

## 7. Lab 4：SimOS 多任务进程调度器与系统调用网关 (`lab4_preempt_sched`)

### 7.1 实验学习目标
1. 掌握操作系统微内核的核心数据结构：**进程控制块（PCB，136B）**、任务状态机（`READY / RUNNING / EXITED`）与独立用户栈/内核栈空间隔离。
2. 彻底理清操作系统中**两类截然不同的上下文保存机制**：硬件中断/系统调用边界的 **陷阱帧（TrapFrame，272B，保存全部通用寄存器 + `sstatus` + `sepc`）** 与内核态协程调度器边界的 **被调用者保存上下文（Context，120B：`ra, sp, s0..s11`）**。
3. 实现标准 RISC-V Linux 兼容系统调用号分发器（`SYS_WRITE = 64`、`SYS_YIELD = 124`、`SYS_EXIT = 93`）与 CLINT 时间片抢占轮转调度器。

### 7.2 理论背景与软硬件交互关键点

```mermaid
sequenceDiagram
    participant U1 as "Task A (User Mode)"
    participant TRAP as "s_trap_entry (Supervisor)"
    participant SCHED as "swtch & scheduler"
    participant U2 as "Task B (User Mode)"

    U1->>TRAP: ecall (SYS_YIELD) 或 CLINT 抢占中断
    Note over TRAP: csrrw sp, sscratch, sp 原子换入 Task A 内核栈\n保存 272B TrapFrame
    TRAP->>SCHED: 调用 yield -> swtch(&TaskA.ctx, &Sched.ctx)
    SCHED->>SCHED: 轮转选取下一个 READY 任务 Task B\nswtch(&Sched.ctx, &TaskB.ctx)
    SCHED-->>TRAP: 返回至 Task B 的内核栈陷阱出口
    Note over TRAP: 从 Task B TrapFrame 恢复 GPR 与 sepc/sstatus\ncsrrw sp, sscratch, sp 换回用户栈并执行 sret
    TRAP-->>U2: 精确恢复至 Task B 上次被挂起/抢占的指令继续运行
```

### 7.3 `SimCore Studio` 白盒观测与实操步骤
1. 加载 `Lab 4` 并点击 **运行**，在 UART 终端观察 `Task A`、`Task B`、`Task C` 交替打印各自进度直至全部调用 `SYS_EXIT` 被调度器回收；
2. 切换至中央面板 **`火焰图与轨迹导出 (#tabFlamegraph)`** 标签页：内嵌 SVG 火焰图直观展示 `scheduler`、`s_trap_entry`、`sys_write` 与三个用户任务各自消耗的 CPU 周期比例；点击下载 `Perfetto Trace (.json)` 拖入 `ui.perfetto.dev` 可在时间轴上放大查看每一次时间片切换跨度。

### 7.4 自动评测准则与拓展思考
- **自动评分判定**：`250,000` 周期内 3 个并发 U 态任务全部正常走完系统调用与抢占轮转并安全退出，输出 `[PASS] Lab4: SimOS Multitasking Scheduler & Syscalls Verified!`。
- **拓展练习**：为 `PCB` 增加优先级字段 `priority` 与剩余时间片 `ticks_left`，将简单 Round-Robin 升级为多级反馈队列（MLFQ）或 Stride 步长比例份额调度器。

---

## 8. Lab 5：VirtIO-MMIO v2 块设备驱动与描述符链 DMA (`lab5_virtio_blk`)

### 8.1 实验学习目标
1. 掌握 OASIS **VirtIO-MMIO v2**（基址 `0x1000_1000`）标准设备探测与四步握手状态机协议。
2. 掌握 **Split Virtqueue** 三大内存共享环（`Descriptor Table`、`Available Ring`、`Used Ring`）的无锁生产者—消费者索引推进机制。
3. 编写完整的三段式块设备 DMA 描述符链（`16B Request Header -> 512B Data Sector -> 1B Device Status`），实现磁盘扇区持久化写入、读回与逐字节完整性校验。

### 8.2 理论背景与软硬件交互关键点
块设备一次扇区读写需要串联 3 个 16 字节描述符（通过 `flags = VRING_DESC_F_NEXT (1)` 链接，设备写入槽位额外置位 `VRING_DESC_F_WRITE (2)`）：
- **扇区写请求（`VIRTIO_BLK_T_OUT = 1`）**：Desc 0（Header，只读）-> Desc 1（512B 源缓冲区，只读）-> Desc 2（1B 状态字节，`F_WRITE`）；
- **扇区读请求（`VIRTIO_BLK_T_IN = 0`）**：Desc 0（Header，只读）-> Desc 1（512B 目的缓冲区，`F_WRITE | F_NEXT`）-> Desc 2（1B 状态字节，`F_WRITE`）；
驱动将链首索引 `0` 填入 `avail.ring[avail.idx % N]`，执行 `fence rw, rw` 内存屏障后递增 `avail.idx` 并向 `QueueNotify (0x050)` 写 `0`，待 `used.idx` 前进且状态字节等于 `0` 后通过 `InterruptACK (0x064)` 应答中断。

### 8.3 `SimCore Studio` 白盒观测与实操步骤
1. 加载 `Lab 5`，运行完成后在右侧 **物理内存查看器** 中对比源写入缓冲区与独立读回缓冲区的 512 字节十六进制内容；
2. 结合 `simcore-trace::FaultInjector`（单元测试或扩展脚本）对第 0 扇区注入 `CorruptVirtioSector` 单字节翻转故障，验证内核校验和逻辑能否精确拦截静默磁盘数据损坏（Silent Data Corruption）。

### 8.4 自动评测准则与拓展思考
- **自动评分判定**：完成扇区 0 的 DMA 写入与异地缓冲区读回，512 字节校验和比对完全一致，输出 `[PASS] Lab5: VirtIO-MMIO Block Sector R/W Checksum Verified!`。

---

## 9. Lab 6：双核 SMP 协同唤醒与 RV64A 原子自旋锁同步 (`lab6_smp_spinlock`)

### 9.1 实验学习目标
1. 掌握对称多处理（SMP）系统的主从核启动模型：Hart 0 上电运行，从核 Hart 1 处于 `STOPPED` 状态等待 **`SimSBI HSM` (`EID=0x48534D, FID=0 sbi_hart_start`)** 异步唤醒。
2. 理解普通 `ld + addi + sd` 在多核交错执行下的 **丢失更新（Lost Update）竞争漏洞**，掌握使用 **RV64A** `amoswap.w.aq` / `amoswap.w.rl` 实现 Acquire-Release 自旋互斥锁及 `amoadd.d.aqrl` 无锁原子累加。
3. 在微架构层面实时观察双核并发争用同一把自旋锁时触发的 **MESI 总线独占读（`BusRdX`）、远端缓存行作废（`Invalidation`）与 64B 乒乓效应**。

### 9.2 理论背景与软硬件交互关键点
自旋锁加锁与解锁的核心指令序列及内存序语义如下：
```riscv
# Acquire Lock: 原子将 1 换入 spinlock_word，若旧值为 1 说明锁已被他核持有，继续自旋
1:  li              t1, 1
    amoswap.w.aq    t2, t1, (a0)
    bnez            t2, 1b

    # --- 临界区：安全执行非原子 ld -> addi -> sd 共享计数器更新 ---

# Release Lock: 携带 release 语义写入 0，确保临界区内所有访存在锁释放前全局可见
    amoswap.w.rl    zero, zero, (a0)
```
在 `Lab 6` 中，Hart 0 与 Hart 1 并发对 `locked_counter` 与 `atomic_counter` 各执行 100 次累加，最终严格断言两者均等于 **`200`**。

### 9.3 `SimCore Studio` 白盒观测与实操步骤
1. 加载 `Lab 6`（工作台自动切换为双核 SMP 模式，顶部选择器出现 **`Hart 0` / `Hart 1`**）；
2. 单步或分段运行，随时切换 `Hart 0` 与 `Hart 1` 观察两核拥有各自独立的栈指针 `sp` 与程序计数器 `PC`，却共享同一物理内存中的 `spinlock_word`；
3. 切换至中央面板 **`微架构流水线 & 前沿剖析 (#tabMicroarch)`**，查看底部 **多核 SMP MESI 侦听一致性矩阵**：观察 `spinlock_word` 所在 64B 缓存行在 Hart 0 与 Hart 1 之间经历 `M <-> I` 状态交替与 `ping_pong_events` 计数增长。

### 9.4 自动评测准则与拓展思考
- **自动评分判定**：双核配置（`--harts 2`）下受锁保护计数与原子计数均严格等于 `200`，输出 `[PASS] Lab6: SMP Dual-Hart Atomic Spinlock Counter = 200 Verified!`。
- **拓展练习**：对比“直接 `amoswap` 紧密自旋”与“Test-and-Test-and-Set（先用普通 `lw` 在 `Shared` 状态只读轮询，观察到 `0` 后再发 `amoswap`）”两种锁实现下的 `MESI BusRdX` 总线事务次数差异。

---

## 10. Lab 7：分支预测准确率与 L1-D 缓存局部性微架构剖析 (`lab7_branch_locality`)

### 10.1 实验学习目标
1. 定量理解程序控制流特征（规律循环分支 vs 16 位 Galois LFSR 伪随机分支）对静态预测、2-bit `Bimodal`、`GShare`、`Tournament` 以及顶会级 **`Seznec TAGE`** 预测器 **MPKI** 的巨大影响。
2. 定量理解数据空间局部性：在 64 字节缓存行架构下，对比 **连续步长 `Stride-8B`**（每行 8 次访问仅 1 次冷缺失，命中率 $\approx 87.5\%+$）与 **跨缓存行跳跃 `Stride-64B`**（每次访问均跨越新行）对 L1-D 命中率及 **`Chen & Baer RPT` 硬件步长预取器** 的响应行为。
3. 借助单发射 5 级与双发射超标量流水线瀑布图，识别 `Load-Use` 停顿气泡与分支冲刷惩罚。

### 10.2 `SimCore Studio` 与 `simcore bench` 观测步骤
1. 在命令行运行 `./target/release/simcore bench`，直接获取 `Lab 7` 负载在 5 类分支预测器与 `TAGE` 下的精确准确率、MPKI 对照表；
2. 在 `SimCore Studio` 中加载 `Lab 7` 运行后打开 **`#tabMicroarch`**：
   - 查看 **TAGE 5 段式 Provider 分布条**（观察长历史表 $T_3/T_4$ 如何在周期性相关分支中接管预测并显著压低 MPKI）；
   - 查看 **Chen & Baer RPT 四状态面板**，观察 `Stride-8B` 与 `Stride-64B` 规整步长如何迅速推进至 `Steady` 状态并发出高准确率预取请求；
   - 在 **`#tabFlamegraph`** 点击导出 **`Konata Pipeline (.kanata)`**，使用开源 Konata 查看器缩放浏览每条指令在双发射通道中的驻留周期与数据唤醒边。

### 10.3 自动评测准则与拓展思考
- **自动评分判定**：四组微架构剖析子负载校验和全部正确，输出 `[PASS] Lab7: Branch & Cache Locality Workload Completed!`。
- **拓展练习**：将伪随机分支中的条件累加改写为无分支算术掩码形式（模拟 RVA23 `Zicond` 无分支选择思想），对比总流水线周期 `total_cycles` 的下降幅度。

---

## 11. Lab 8：SysC 优化编译器内核诊断终端与交叉编译剖析 (`lab8_sysc_shell`)

### 11.1 实验学习目标
1. 贯通“编译原理 + 操作系统”全链路：使用高级系统语言 **SysC** 编写直接运行在裸机 M 态上的嵌入式内核诊断终端（[`labs/lab8_sysc_shell/kernel.sc`](../labs/lab8_sysc_shell/kernel.sc)）。
2. 综合运用自然对齐结构体（`struct ShellContext`、`struct DiagRecord`）、全局签名数组 `g_signature[4]`、指针缩放算术、`csr_read`（自省 `mhartid`、`misa`、`mcycle`）与 `mmio_read8/write8` 串口驱动。
3. 定量剖析 `-O0`、`-O1`、`-O2`、`-O3 (RVA23)` 四档编译优化在三地址码（TAC IR）层与 RV64 汇编层对指令条数及真实模拟执行周期的消减效果。

### 11.2 理论背景与优化焦点
`kernel.sc` 构造了包含系统编译优化特征的诊断函数与哈希核验循环：
- 编译期地址常量表达式 `UART_THR = UART0_BASE + 0`、`LSR_THR_EMPTY = 1 << 5` 在 `-O1..-O3` 下被常量折叠；
- 结构体字段寻址 `ctx->passed_cnt` 与数组偏移在 `-O2` 跨块地址传播中被合并为单条带立即数偏移的 `lw/sw` 指令；`-O3` 进一步激活局部 `CSE`、`Zba` 变址寻址与 `Zicond` 无分支条件转换；
- 校验和计算中的 2 的幂次乘除与掩码运算经**强度削减**转换为单周期 `slli` / `srli` / `andi`，且无用中间临时变量被死代码消除（DCE）裁剪。

### 11.3 `SimCore Studio` 与 CLI 编译对比实操步骤
1. 使用命令行对比 `-O0` 与 `-O3` 的中间表示与汇编产出：
   ```bash
   ./target/release/simcore cc labs/lab8_sysc_shell/kernel.sc -O0 --emit-ir --emit-asm
   ./target/release/simcore cc labs/lab8_sysc_shell/kernel.sc -O3 --emit-ir --emit-asm
   ```
2. 在 `SimCore Studio` 左侧切换至 **`SysC 编译器 (#tabSysC)`** 面板：依次切换 `-O0`、`-O1`、`-O2` 与 **`-O3 (RVA23)`** 并点击 **`编译 SysC 并加载`**，界面并排展示 TAC IR 从 `446` 条降至 `363` 条（`-18.6%`）、生成包含 `sh2add/sh3add` 与 `czero.eqz/nez` 的汇编代码（`.text` 缩减 `-29.0%`，周期缩减 `-27.5%`），并在 **`#tabMicroarch`** 观察 `4-Wide OoO` 将有效 IPC 提升至 `2.721`（`3.26x` 加速）。

### 11.4 自动评测准则与拓展思考
- **自动评分判定**：`SysC` 源码零错误编译汇编，裸机执行完成全部硬件 CSR 探针与内存哈希自检，输出 `[PASS] Lab8: SysC Optimizing Compiler Kernel Shell & Diagnostics Verified!` 且 `exit_code == 0`。

---

## 12. Lab 9：RVA23 位操作/条件选择扩展与 Sstc 零陷入定时器 (`lab9_rva23_sstc`)

### 12.1 实验学习目标
1. 掌握 **RISC-V RVA22 / RVA23 Application Profile** 核心标量扩展：**`Zba` 地址生成**（`sh1add/sh2add/sh3add/add.uw/slli.uw`）与 **`Zbb` 基础位操作**（`rev8` 大端序设备树魔数翻转、`orc.b` 字节并行非零扫描、`clz/cpop/andn/max`）。
2. 掌握 **`Zicond` v1.0 无分支条件清零扩展**（`czero.eqz` / `czero.nez`），将易产生误预测的条件跳转改写为算术数据流三元选择（`cond ? A : B`）。
3. 对比 Lab 2 传统 M 态转发时钟与 **`Sstc`（Supervisor-mode Timer Interrupts）扩展**：开启 `menvcfg.STCE (bit 63)` 后由 S 态直写 `stimecmp (CSR 0x14D)`，实现全程 `0` 次 M 态陷入的内核时钟中断处理。

### 12.2 理论背景与软硬件交互关键点
- **16 项硬件 PMP 初始化与 `andn` 降权**：`_start` 首先设置 `pmpaddr0 = -1`、`pmpcfg0 = 0x1F`（全地址空间 NAPOT `R/W/X` 授权），开启 `mcounteren = 0x07` 与 `menvcfg.STCE = 1 << 63`，并使用 `Zbb` 指令 `andn t0, t0, t1` 清除 `mstatus.MPP` 位降权进入 S 态；
- **`Sstc` 零陷入硬件闭环**：M 态在 `mtvec` 注册监控计数器 `m_trap_count`；S 态直接读取 `time` 并写入 `csrw stimecmp, t0` 设定阈值。当 `CLINT.mtime >= stimecmp` 时，硬件直通拉高 `mip.STIP (bit 5)` 进入 S 态 `stvec`，在 S 态内重装下一次 `stimecmp` 即可撤销中断请求，连续响应 3 次时钟中断后核验 **`m_trap_count == 0`**。

### 12.3 `SimCore Studio` 与 `simcore tui` 观测步骤
1. 在终端运行无头座舱批处理观察 RVA23 执行与乱序流水线：`./target/release/simcore tui lab9 --cmds "s 10; b 2; ooo; q"`；
2. 在 `SimCore Studio` 加载 `Lab 9` 运行完毕后查看右侧 **CSR 面板** 与 **Trap 日志**：确认 3 条 `SupervisorTimer` 中断记录目标特权级全为 `S`，且 `M` 态周期仅占上电初始化阶段。

### 12.4 自动评测准则与拓展思考
- **自动评分判定**：`7,400` 周期内通过 `Zba/Zbb/Zicond` 向量自检与 3 次 `Sstc` 直通定时中断（M 态陷入数严格为 `0`），输出 `[PASS] Lab9: RVA23 Zba/Zbb/Zicond & Sstc Zero-Trap Timer Verified!`。

---

## 13. Lab 10：Sv39 按需调页与写时复制 (CoW) 缺页异常恢复 (`lab10_cow_demand_paging`)

### 13.1 实验学习目标
1. 在真实 `U <-> S` 特权隔离与硬件 `Sv39` 页表上实现 **惰性按需调页（Lazy / Demand Paging）**。
2. 掌握 Unix/Linux `fork()` 进程创建的核心机制——**写时复制（Copy-on-Write, CoW）**：利用 Sv39 页表项第 8 位软件保留位 **`RSW (PTE_COW_BIT = 0x100)`** 区分只读权限违规与待分裂的共享 CoW 页。
3. 走通“`StorePageFault (scause = 15)` 捕获 -> 读取故障虚址 `stval` -> 分配新 4KiB 物理帧 -> 拷贝父页 4096 字节数据 -> 重映射叶 PTE 为 `R|W|U|A|D|V` 并清除 `COW` 位 -> 执行 `sfence.vma va, zero` 击落旧快表 -> `sret` 重执行原 `sd` 指令”的完整流程。

### 13.2 理论背景与用户虚存布局设计
`Lab 10` 为 U 态测试进程构建了四段虚拟页（位于 `VPN[2] = 1`）：
- `VA 0x4000_0000`：U 态代码页（`PTE_USER_RX = 0x5B`）；
- `VA 0x4000_1000`：U 态用户栈（`PTE_USER_RW = 0xDF`）；
- **`VA 0x4000_2000`（惰性堆页）**：初始叶 PTE `V = 0`；当 U 态首次执行 `ld` 读取该页时触发 **`LoadPageFault (13)`**，`s_vm_trap_handler` 从物理页池分配清零新页、填入 `PTE_USER_RW` 并刷新 `sfence.vma` 后直接 `sret`（注意缺页异常返回不能给 `sepc` 加 4，需重新执行原访存指令）；
- **`VA 0x4000_3000`（共享只读 CoW 页）**：初始指向预填魔数的共享父物理页，标志为 `PTE_USER_COW_RO = 0x153`（`W = 0` 且置位 `RSW bit 8`）。U 态首次只读 `ld` 直接命中；随后执行 `sd` 写入新值触发 **`StorePageFault (15)`**，内核分配独立私有物理页、完整复制 4KiB 内容并升级可写权限，验证虚拟地址读出新写入值而原父物理页内容保持不变。

### 13.3 `SimCore Studio` 白盒观测步骤
1. 在 `SimCore Studio` 加载 `Lab 10` 并点击运行，随后点击 **`回退至上次Trap`** 定位到 `StorePageFault (scause=15, stval=0x40003000)` 现场；
2. 对比异常处理前后的右侧 **Sv39 页表透视面板**：观察 `0x4000_3000` 对应的物理页帧基址 `pa_start` 从共享父页切换至新分配私有页，同时权限标志由 `DAGU--RV` 升级为 `DAGU-WRV`。

### 13.4 自动评测准则与拓展思考
- **自动评分判定**：`10,579` 周期内依次完成惰性调页恢复、CoW 写时复制分裂与父子物理页隔离校验，输出 `[PASS] Lab10: Sv39 Demand Paging & Copy-on-Write Page Fault Recovery Verified!`。
- **拓展练习**：为每个物理页帧引入引用计数数组 `refcnt[ppn]`，实现“当最后一个共享进程触发 CoW 时无需拷贝直接原地升级 `PTE_W`”的优化策略。

---

## 14. Lab 11：Sv48 四级页表虚存、Zbs 位图页框分配与 VirtIO-RNG 熵源 (`lab11_sv48_virtio_rng`)

### 14.1 实验学习目标
1. 掌握服务器级 256 TiB 虚拟地址空间 **`Sv48`（`SATP.MODE = 9`）** 四级页表（`L3 -> L2 -> L1 -> L0`）构建方法及 Bit-47 符号扩展规范地址校验。
2. 掌握完整 RISC-V `B` 扩展中的 **`Zbs` 单比特操作指令集**（`bset[i]`、`bclr[i]`、`binv[i]`、`bext[i]`），编写单周期无掩码物理页框位图分配器。
3. 掌握 VirtIO-MMIO v2 硬件随机源设备 **`VirtIO-RNG`（基址 `0x1000_2000`，`DeviceID = 4`，PLIC `IRQ 2`）** 的设备探测与内核地址空间随机化（KASLR）熵种子采样流程。

### 14.2 理论背景与软硬件交互关键点
- **`Zbs` 物理页框位图管理**：传统内核页框分配器标记第 $k$ 号页框需要 `li + sll + or/andnot` 多条指令；借助 `Zbs` 扩展，分配页框置位直接写 `bset a0, a0, a1`，测试空闲状态写 `bext t0, a0, a1`，释放页框清零写 `bclr a0, a0, a1`，配合 `Zbb` `cpop` 单指令统计已分配总页框数。
- **`Sv48` 四级页表与 48 位规范高半核跳转**：在 S 态构建四级页表映射 `UART0 (0x1000_0000)`、`VirtIO-RNG (0x1000_2000)`、内核恒等区 `0x8000_0000` 以及 48 位规范高半核别名 **`0xFFFF_8000_8000_0000`**（`VPN[3] = 256`，高 16 位全为 `1` 等于第 47 位），写入 `satp (MODE = 9)` 并执行 `sfence.vma` 后跳转至高端虚拟地址验证 `(pc >> 32) == 0xFFFF8000`，再从 `VirtIO-RNG` `+0x100` 熵窗口读取连续不重复的 64 位非零随机种子。

### 14.3 `SimCore Studio` 与 `simcore tui` 观测步骤
1. 在终端运行 `simcore tui lab11 --cmds "c; pt; q"`，直接观察终端页表窗格输出 `mode=Sv48 | satp=0x9000000000080002` 与 `0xffff800080000000 -> 0x80000000` 区间合并结果；
2. 在 `SimCore Studio` 加载 `Lab 11` 运行后打开虚存面板，检视 `Sv48` 四级转换卡片（`VPN[3]..VPN[0]`）并通过内存面板快捷按钮跳转检视 `0x10002000 RNG` 寄存器状态。

### 14.4 自动评测准则与综合进阶衔接（`SimOS v1.0`）
- **自动评分判定**：`3,827` 周期内完成 `Zbs` 位图分配自检、`Sv48` 高半核取指与 `VirtIO-RNG` 熵读取，输出 `[PASS] Lab11: Sv48 4-Level Paging, Zbs Bitmap & VirtIO-RNG Entropy Verified!`。
- **综合系统进阶**：完成全部 11 阶基础实验后，学生可进一步研读仓库 [`simos/`](../simos/README.md) 目录下的 **`SimOS v1.0` 微内核与三大 `SysC -O3` 系统应用**（矩阵局部性 `matrix_roofline.sc`、恒定时间密码哈希 `rva23_crypto_hash.sc`、伙伴分配器 `buddy_alloc_sim.sc` 及 `SimFS` 磁盘镜像工具），开展期末综合课程设计。

---

## 15. 教师自动化评测、差分防作弊与高阶拓展方案

为减轻大班教学的实验批改工作量并保证评测客观性，SimCore 提供了三层自动化验证机制：

1. **批量回归与 `DiffTest` 锁步核验**：
   执行 `simcore lab --verify-all --difftest` 可在短时间内完成全部 **11 个实验**（共 `91,522` 条指令、`91,570` 次锁步状态帧比对）的编译/汇编、全系统执行、UART 通关标识核对与零偏差验证；同时可通过 `simcore fuzz --cases 200 --steps 1000` 对模拟器本身做随机指令差分自检。
2. **基于 `SimProbe` 的非侵入式过程性评分**：
   针对硬编码串口输出字符串的投机做法，助教可通过 `simcore-frontier::SimProbeVm` 在宿主侧挂载零侵入探针：例如在 `Lab 3` / `Lab 11` 挂载 `OnPc` 验证 `Sv39/Sv48` 高半核入口确被执行；在 `Lab 9` 核查 M 态陷阱计数为 `0`；在 `Lab 10` 挂载 `OnTrap` 核验 `scause = 13` 与 `scause = 15` 确被触发并恢复。
3. **基于 `FaultInjector` 的内核容错拓展实验**：
   教师可启用 `simcore-trace::FaultInjector` 注入周期性虚假外部中断（`InjectSpuriousIrq`）或磁盘扇区比特翻转（`CorruptVirtioSector`），考察学生 PLIC 驱动与块设备校验重试逻辑的健壮性。

---

## 16. 学生常见内核缺陷排障实战图谱（Time-Travel + TUI + GDB RSP）

本节归纳十一阶实验中常见的 **10 类底层内核缺陷模式**，并给出利用 **SimCore 时间旅行逆向调试**、**`simcore tui`** 与 **GDB RSP 逆向单步** 的定位方法。

### 16.1 十类常见实验缺陷与 SimCore 白盒排障对照表

| 关联实验 | 常见学生代码缺陷模式 | 传统模拟器（QEMU）表现 | SimCore 白盒排障与定位路径 |
| :--- | :--- | :--- | :--- |
| **Lab 1** | 忘记初始化 `sp` 或在子函数中覆盖 `ra` 后执行 `ret` | 跳入 `0x0000_0000` 触发访问异常卡死 | 点击 `回退至上次Trap`，直接看到 `jalr zero, 0(ra)` 执行前 `ra == 0` 或指向自身造成死循环 |
| **Lab 2** | 同步 `ecall` 异常处理未给 `sepc` 加 4，或时钟中断误给 `sepc` 加 4 | 重复陷入同一条 `ecall`，或漏执行被抢占的用户态指令 | 在 Trap 日志核对连续两条记录的 `epc`；用 GDB 连接 `:1234` 执行 `reverse-stepi` (`$bs`) 检查 `sret` 前 `sepc` 值 |
| **Lab 3/11** | 在 Machine 态直接写 `satp` 以为分页已生效，或 S 态写 `satp` 前遗漏 `0x8000_0000` 恒等映射 | 前者高地址跳转报 `InstructionAccessFault`；后者写 `satp` 下一拍死循环陷入 `stvec` | 右侧虚存面板实时标注生效模式（`Bare/Sv39/Sv48`）与合并映射表，直观定位缺失的恒等区间 |
| **Lab 3/10** | 修改内存中页表项（如 CoW 升级 `PTE_W`）后漏写 `sfence.vma` | 旧只读映射残留在 `SoftTLB` 中导致重复触发 `StorePageFault` | 查看硬件剖析面板中 `TLB Flush` 计数，或在 `simcore tui` 中执行 `trap` 回退单步检查 `sfence.vma` |
| **Lab 4** | `s_trap_entry` 出口在恢复通用寄存器后忘记再次执行 `csrrw sp, sscratch, sp` | 第 1 次进入用户态正常，第 2 次系统调用将用户栈指针当作内核栈覆写代码段 | 利用 `Time-Travel` 倒退 10 步对比进出 `s_trap_entry` 前后的 `sp` 与 `sscratch` 对偶性 |
| **Lab 5** | VirtIO 读扇区请求忘记给第 1 个数据描述符设置 `VRING_DESC_F_WRITE (2)` | 设备拒绝向只读描述符做 DMA 写回，缓冲区全为 `0` 且状态字节返回 `IOERR` | 在内存查看器检视 `QueueDesc` 物理地址处的 16B 结构体 `flags` 字段与 `UsedRing` 返回值 |
| **Lab 6** | 从核 `hart1_entry` 误与主核共用同一个 `boot_stack_top` 栈顶地址 | 双核并发函数调用互相覆盖栈帧保存的 `ra`，引发异常跳转 | 切换顶部 `Hart 0` 与 `Hart 1` 视图，发现两核 `sp (x2)` 落在同一 4KB 栈帧区间 |
| **Lab 8** | SysC 指针运算对 `u64* p` 手动多乘了一次 `* 8`（写成 `p + i * 8`） | 实际跨过 64 字节越界读写相邻全局变量 | 在 `#tabSysC` 打开 `-O0` TAC IR 视图，看到前端已自动生成 `i * 8` 指针步长缩放指令 |
| **Lab 9** | S 态直接读写 `stimecmp` 前忘记在 M 态置位 `menvcfg.STCE` 与 `mcounteren.TM` | S 态访问 `0x14D` 触发 `IllegalInstruction (scause=2)` | 在 Trap 日志观察 `tval` 编码并回退检查 `menvcfg` 第 63 位状态 |
| **Lab 10** | 缺页异常处理完毕执行 `sret` 前多写了 `addi sepc, sepc, 4` | 跳过触发缺页的 `ld/sd` 指令，导致寄存器未加载数据而后续校验失败 | 在 `simcore tui` 输入 `trap` + `s` 检查 `sret` 返回地址是否重指原访存指令 |

### 16.2 使用 `gdb-multiarch` 与 `simcore tui` 进行时间旅行逆向联合调试

```bash
# 方式 A：纯终端 ANSI 多窗格交互座舱（支持 s 单步 / b N 逆向倒退 / trap 回退异常 / pt 页表 / ooo 乱序视图）
./target/release/simcore tui lab10_cow_demand_paging

# 方式 B：启动 GDB RSP 远程调试桩并使用 gdb-multiarch 连接执行 reverse-stepi ($bs)
./target/release/simcore gdb lab4_preempt_sched --port 1234
```

---

## 17. 实验成绩量化评分矩阵与多课程衔接建议

### 17.1 单实验百分制推荐评分细则

| 评价维度 | 分值权重 | 考核内容与验证手段 |
| :--- | :---: | :--- |
| **1. 基础功能通关（自动化评测）** | **50 分** | 通过 `simcore lab <id>` 验证：在规定 `max_cycles` 内正常退出（`exit_code == 0`），无未处理异常，UART 输出匹配验证标志 |
| **2. 锁步语义严谨性（`DiffTest`）** | **15 分** | 通过 `simcore lab <id> --difftest`：确保未依赖未初始化内存或非法特权级副作用，通过锁步一致性检查 |
| **3. 过程性行为核查（`SimProbe`）** | **15 分** | 助教脚本通过 `SimProbeVm` 核查关键内核函数调用次数、高半核 PC 覆盖、缺页恢复次数与双核并发度 |
| **4. 微架构与性能剖析实验报告** | **20 分** | 学生提交导出的 **SVG 火焰图**、**Berkeley Roofline 屋顶图**、**Perfetto 时序图** 或 **OoO / TAGE / RPT / MESI / TAC IR 分析报告** |

### 17.2 面向不同专业课程的模块化裁剪组合方案

1. **《操作系统原理实验》（推荐选配：Lab 1 + Lab 2 + Lab 3 + Lab 4 + Lab 5 + Lab 6 + Lab 10 + Lab 11 + `SimOS`）**：
   覆盖裸机引导、中断委托、Sv39/Sv48 分页、抢占式多任务调度、VirtIO-Blk/RNG 驱动、多核 SMP 自旋锁以及按需调页与写时复制（CoW）。
2. **《计算机体系结构实验》（推荐选配：Lab 1 + Lab 3 + Lab 6 + Lab 7 + Lab 9）**：
   覆盖 RV64IMAC + **RVA23 (`B + Zicond + Sstc`)**、5 级 / 双发射 / **`4-Wide OoO (ROB/PRF/LSQ)`**、Seznec `TAGE`、Chen & Baer `RPT`、多核 `MESI` 与 **Berkeley `Roofline`** 瓶颈归因。
3. **《编译原理课程设计》（推荐选配：Lab 1 + Lab 8 + Lab 9）**：
   剖析并扩展 `SysC` 前端与 `-O0..-O3 (RVA23)` 优化器（局部 `CSE`、`Zba` 变址合成、`Zicond` 无分支选择、`Zbb/Zbs` 位操作与寄存器活性窥孔）。

---

## 附录：十一阶实验源码文件、入口约定与评测命令速查表

| 实验编号与 ID | 核心源码路径 | 实验元数据配置 | 入口地址与核数 | 单实验评测与剖析命令 |
| :--- | :--- | :--- | :---: | :--- |
| **`lab1_hello_uart`** | [`labs/lab1_hello_uart/kernel.S`](../labs/lab1_hello_uart/kernel.S) | [`lab.toml`](../labs/lab1_hello_uart/lab.toml) | `0x8000_0000` (1H) | `simcore lab lab1_hello_uart --difftest` |
| **`lab2_trap_timer`** | [`labs/lab2_trap_timer/kernel.S`](../labs/lab2_trap_timer/kernel.S) | [`lab.toml`](../labs/lab2_trap_timer/lab.toml) | `0x8000_0000` (1H) | `simcore lab lab2_trap_timer --difftest` |
| **`lab3_sv39_paging`** | [`labs/lab3_sv39_paging/kernel.S`](../labs/lab3_sv39_paging/kernel.S) | [`lab.toml`](../labs/lab3_sv39_paging/lab.toml) | `0x8000_0000` (1H) | `simcore serve --lab lab3_sv39_paging` |
| **`lab4_preempt_sched`** | [`labs/lab4_preempt_sched/kernel.S`](../labs/lab4_preempt_sched/kernel.S) | [`lab.toml`](../labs/lab4_preempt_sched/lab.toml) | `0x8000_0000` (1H) | `simcore run labs/lab4_preempt_sched/kernel.S --flamegraph lab4.svg --perfetto lab4.json` |
| **`lab5_virtio_blk`** | [`labs/lab5_virtio_blk/kernel.S`](../labs/lab5_virtio_blk/kernel.S) | [`lab.toml`](../labs/lab5_virtio_blk/lab.toml) | `0x8000_0000` (1H) | `simcore lab lab5_virtio_blk --difftest` |
| **`lab6_smp_spinlock`** | [`labs/lab6_smp_spinlock/kernel.S`](../labs/lab6_smp_spinlock/kernel.S) | [`lab.toml`](../labs/lab6_smp_spinlock/lab.toml) | `0x8000_0000` (2H) | `simcore run labs/lab6_smp_spinlock/kernel.S --harts 2 --difftest` |
| **`lab7_branch_locality`** | [`labs/lab7_branch_locality/kernel.S`](../labs/lab7_branch_locality/kernel.S) | [`lab.toml`](../labs/lab7_branch_locality/lab.toml) | `0x8000_0000` (1H) | `simcore run labs/lab7_branch_locality/kernel.S --pipeline ooo --roofline lab7_roof.svg` |
| **`lab8_sysc_shell`** | [`labs/lab8_sysc_shell/kernel.sc`](../labs/lab8_sysc_shell/kernel.sc) | [`lab.toml`](../labs/lab8_sysc_shell/lab.toml) | `0x8000_0000` (1H) | `simcore cc labs/lab8_sysc_shell/kernel.sc -O3 --emit-ir --emit-asm` |
| **`lab9_rva23_sstc`** | [`labs/lab9_rva23_sstc/kernel.S`](../labs/lab9_rva23_sstc/kernel.S) | [`lab.toml`](../labs/lab9_rva23_sstc/lab.toml) | `0x8000_0000` (1H) | `simcore tui lab9_rva23_sstc --cmds "s 10; ooo; q"` |
| **`lab10_cow_demand_paging`** | [`labs/lab10_cow_demand_paging/kernel.S`](../labs/lab10_cow_demand_paging/kernel.S) | [`lab.toml`](../labs/lab10_cow_demand_paging/lab.toml) | `0x8000_0000` (1H) | `simcore lab lab10_cow_demand_paging --difftest` |
| **`lab11_sv48_virtio_rng`** | [`labs/lab11_sv48_virtio_rng/kernel.S`](../labs/lab11_sv48_virtio_rng/kernel.S) | [`lab.toml`](../labs/lab11_sv48_virtio_rng/lab.toml) | `0x8000_0000` (1H) | `simcore tui lab11_sv48_virtio_rng --cmds "c; pt; q"` |

> **说明**：每个实验子目录下均附有独立实验说明文件（`labs/lab*/README.md`），综合微内核实践位于 [`simos/README.md`](../simos/README.md)。
