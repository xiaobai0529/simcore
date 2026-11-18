# SimCore 八阶贯通式操作系统与计算机系统实验教学指导书

> **适用课程**：《操作系统原理与实验》《计算机体系结构》《编译原理与系统实践》《计算机系统基础（ICS）》  
> **开发高校与团队**：复旦大学 `SimCore` 团队（`T2026102469913154`）  
> **文档许可**：`CC-BY-SA 4.0`

---

## 目录

1. [实验教学设计理念：破解传统系统实验三大痛点](#1-实验教学设计理念破解传统系统实验三大痛点)
2. [八阶递进式实验课程体系总览与学时规划](#2-八阶递进式实验课程体系总览与学时规划)
3. [实验环境准备与通用实验工具链指南](#3-实验环境准备与通用实验工具链指南)
4. [Lab 1：裸机启动与 NS16550A 串口驱动 (`lab1_hello_uart`)](#4-lab-1裸机启动与-ns16550a-串口驱动-lab1_hello_uart)
5. [Lab 2：M/S 特权级切换、异常委托与 CLINT 时钟中断 (`lab2_trap_timer`)](#5-lab-2ms-特权级切换异常委托与-clint-时钟中断-lab2_trap_timer)
6. [Lab 3：Sv39 三级页表构建与高半核虚拟内存激活 (`lab3_sv39_paging`)](#6-lab-3sv39-三级页表构建与高半核虚拟内存激活-lab3_sv39_paging)
7. [Lab 4：SimOS 多任务进程调度器与系统调用网关 (`lab4_preempt_sched`)](#7-lab-4simos-多任务进程调度器与系统调用网关-lab4_preempt_sched)
8. [Lab 5：VirtIO-MMIO v2 块设备驱动与描述符链 DMA (`lab5_virtio_blk`)](#8-lab-5virtio-mmio-v2-块设备驱动与描述符链-dma-lab5_virtio_blk)
9. [Lab 6：双核 SMP 协同唤醒与 RV64A 原子自旋锁同步 (`lab6_smp_spinlock`)](#9-lab-6双核-smp-协同唤醒与-rv64a-原子自旋锁同步-lab6_smp_spinlock)
10. [Lab 7：分支预测准确率与 L1-D 缓存局部性微架构剖析 (`lab7_branch_locality`)](#10-lab-7分支预测准确率与-l1-d-缓存局部性微架构剖析-lab7_branch_locality)
11. [Lab 8：SysC 优化编译器内核诊断终端与交叉编译剖析 (`lab8_sysc_shell`)](#11-lab-8sysc-优化编译器内核诊断终端与交叉编译剖析-lab8_sysc_shell)
12. [教师自动化评测、差分防作弊与高阶拓展方案](#12-教师自动化评测差分防作弊与高阶拓展方案)
13. [学生常见内核缺陷排障实战图谱（Time-Travel + GDB RSP）](#13-学生常见内核缺陷排障实战图谱time-travel--gdb-rsp)
14. [实验成绩量化评分矩阵与多课程衔接建议](#14-实验成绩量化评分矩阵与多课程衔接建议)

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

## 2. 八阶递进式实验课程体系总览与学时规划

```mermaid
flowchart TB
    subgraph STAGE1["第一模块：裸机基座、特权中断与虚拟内存 (第 1-6 周)"]
        L1["Lab 1: 裸机启动与 NS16550A 串口\n(栈帧 ABI + MMIO 轮询 + SimSBI 关机)"]
        L2["Lab 2: M/S 特权委托与 CLINT 时钟\n(medeleg/mideleg + mtimecmp + 跨级 ecall)"]
        L3["Lab 3: Sv39 三级页表与高半核激活\n(恒等与高半核双映射 + satp + sfence.vma)"]
        L1 --> L2 --> L3
    end

    subgraph STAGE2["第二模块：微内核进程调度与块设备驱动 (第 7-11 周)"]
        L4["Lab 4: SimOS 多任务抢占调度器\n(136B PCB + swtch + TrapFrame + 系统调用)"]
        L5["Lab 5: VirtIO-MMIO v2 块设备 DMA\n(状态握手 + Split Virtqueue 三段描述符链)"]
        L3 --> L4 --> L5
    end

    subgraph STAGE3["第三模块：多核并发同步、微架构与系统编译 (第 12-16 周)"]
        L6["Lab 6: 双核 SMP 唤醒与原子自旋锁\n(SBI HSM + amoswap.aq/rl + MESI 乒乓剖析)"]
        L7["Lab 7: 分支相关性与缓存局部性剖析\n(LFSR vs 规律分支 + Stride-64B + TAGE/RPT)"]
        L8["Lab 8: SysC 优化编译器内核诊断终端\n(-O0/-O1/-O2 TAC IR 对比 + 结构体与 CSR 原语)"]
        L5 --> L6 --> L7 --> L8
    end
```

### 八阶实验教学参数与核心能力映射表

| 阶次 | 实验目录 (`labs/*`) | 建议学时 | 所需核数 | 周期上限 | 支撑课程模块 | 核心能力培养产出 |
| :---: | :--- | :---: | :---: | :---: | :--- | :--- |
| **Lab 1** | [`lab1_hello_uart`](../labs/lab1_hello_uart) | 2 学时 | 1 Hart | `50,000` | ICS / 设备驱动基础 | 掌握物理内存布局、栈初始化与串口 `LSR/THR` 轮询协议 |
| **Lab 2** | [`lab2_trap_timer`](../labs/lab2_trap_timer) | 4 学时 | 1 Hart | `100,000` | OS 中断与特权架构 | 掌握 `M/S/U` 降权返回、异常/中断委托与 `CLINT` 周期时钟编程 |
| **Lab 3** | [`lab3_sv39_paging`](../labs/lab3_sv39_paging) | 4 学时 | 1 Hart | `120,000` | OS 虚拟内存管理 | 独立构建三级 4KB 页表，理解过渡期恒等映射与高半核虚址跳变 |
| **Lab 4** | [`lab4_preempt_sched`](../labs/lab4_preempt_sched) | 6 学时 | 1 Hart | `250,000` | OS 进程与系统调用 | 实现完整微内核 `PCB`、`sscratch` 双栈切换、`swtch` 与抢占轮转 |
| **Lab 5** | [`lab5_virtio_blk`](../labs/lab5_virtio_blk) | 4 学时 | 1 Hart | `150,000` | OS 文件与存储 I/O | 掌握工业标准 `VirtIO-MMIO v2` 协议与三段式描述符链 DMA 校验 |
| **Lab 6** | [`lab6_smp_spinlock`](../labs/lab6_smp_spinlock) | 4 学时 | **2 Harts** | `200,000` | 多核 OS × 缓存一致性 | 掌握 `SBI HSM` 多核唤醒、`RV64A` 获取释放自旋锁与 `MESI` 观测 |
| **Lab 7** | [`lab7_branch_locality`](../labs/lab7_branch_locality) | 4 学时 | 1 Hart | `200,000` | 计算机体系结构高阶 | 定量剖析 `TAGE` 分支预测 MPKI、`RPT` 硬件预取与 64B 缓存局部性 |
| **Lab 8** | [`lab8_sysc_shell`](../labs/lab8_sysc_shell) | 4 学时 | 1 Hart | `120,000` | 编译原理 × OS 综合 | 用高级系统语言编写裸机诊断内核，透视 `-O0` 至 `-O2` IR 优化全过程 |

---

## 3. 实验环境准备与通用实验工具链指南

所有八阶实验均内置于仓库 [`labs/`](../labs) 目录与 `simcore` 二进制中，无需安装外部交叉编译器即可启动：

```bash
# 1. 编译 SimCore 工作空间
cargo build --workspace --release

# 2. 查看全部 8 个内置实验清单
./target/release/simcore lab --list

# 3. 单独验证某一实验（例如 Lab 3），并同时开启 DiffTest 黄金锁步校验
./target/release/simcore lab lab3_sv39_paging --difftest

# 4. 启动浏览器可视化实验台 SimCore Studio 并预加载指定实验
./target/release/simcore serve --addr 127.0.0.1:8080 --lab lab1_hello_uart
```

打开浏览器访问 `http://127.0.0.1:8080`，学生可在左侧选择 **Lab 1 .. Lab 8**、在线编辑汇编或 `SysC` 源码，在顶部控制栏执行 **单步 (`Step`) / 连续运行 (`Run`) / 时间旅行倒退 (`⏪`) / 多核切换 (`Hart 0..N`)**，并在中央与右侧面板同步观测寄存器、反汇编、UART 终端、Sv39 页表、超标量流水线瀑布图与火焰图。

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
2. **跨特权级系统调用**：配置 `medeleg` 将 `EnvCallFromU (bit 8)` 委托至 S 态处理（`stvec`），而 S 态发出的 `ecall`（`bit 9` 未委托）陷入 M 态或 `SimSBI`。注意同步异常返回前必须手动执行 `sepc = sepc + 4`（或根据压缩指令长度 `+2`）跳过 `ecall` 本身，而异步时钟中断返回必须原样恢复 `epc` 重新执行被抢占指令！

### 5.3 `SimCore Studio` 白盒观测与实操步骤
1. 加载 `Lab 2` 并点击 **运行**，在右侧 **Trap 生命周期日志面板** 观察 3 次时钟中断（`is_interrupt = true, bit 63 = 1`）与同步 `ecall` 异常交替出现的完整轨迹；
2. 点击顶部 **`⏪ 回退至上次Trap`** 按钮！模拟器借助 4KB 脏页快照瞬间停在最近一次陷阱触发前最后一条指令，此时逐步点击 **单步**，亲眼观察硬件在单拍内同时完成：`mepc/sepc <- pc`、`mcause/scause <- cause`、`MPIE <- MIE`、`MIE <- 0`、`PrivMode` 跃迁与 `PC <- mtvec/stvec`！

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
`Lab 3` 在 `.bss` 段静态分配 4KiB 对齐的三级页表页（`pt_root`、`pt_l1_mmio`、`pt_l0_mmio`、`pt_l1_dram`、`pt_l0_dram`），首先从 M 态通过 `mret` 降权进入 S 态（因为 M 态在非 `MPRV` 下永远绕过 `satp` 分页！），随后建立三组核心映射：

| 虚拟地址区间 (Canonical VA) | `VPN[2]` | `VPN[1]` | `VPN[0]` | 目标物理地址 (PA) | 页表项权限标志 (`DAGUXWRV`) | 映射用途 |
| :--- | :---: | :---: | :---: | :--- | :---: | :--- |
| `0x0000_0000_1000_0000` | `0` | `128` | `0` | `0x1000_0000` | `0xC7` (`DA---WRV`) | S 态开启分页后继续访问 `UART0` |
| `0x0000_0000_8000_0000` | `2` | `0` | `0..63` | `0x8000_0000` | `0xCF` (`DA--XWRV`) | **过渡期低地址恒等映射**（支撑 `csrw satp` 后下一条顺序取指） |
| `0xFFFF_FFC0_8000_0000` | `258` | `0` | `0..63` | `0x8000_0000` | `0xCF` (`DA--XWRV`) | **高半核虚拟地址别名**（共享 `pt_l1_dram` 子树！） |

当执行 `csrw satp, t0` 紧接着执行 `sfence.vma` 时，当前 `PC` 仍处于 `0x8000_00xx`；由于 `pt_root[2]` 提供了恒等映射，CPU 得以平滑取出后续 `li t0, HIGH_VA_DELTA; la t1, high_va_entry; add t1, t1, t0; jr t1` 指令序列，一举跃入 `0xFFFF_FFC0_8000_xxxx` 高端内核空间运行！

### 6.3 `SimCore Studio` 白盒观测与实操步骤
1. 加载 `Lab 3`，在 `s_paging_setup` 中的 `csrw satp` 处设置断点并运行至此处：此时右侧 **Sv39 页表透视面板** 显示 `Mode: Bare`；
2. 单步跨过 `csrw satp` 与 `sfence.vma`：页表面板立即自动刷新为 `Mode: Sv39`，无副作用重构器清晰列出合并后的 3 条映射区间（`4 KiB` UART0 + 两段 `256 KiB` 低/高内核空间）！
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
2. 切换至中央面板 **`火焰图与轨迹导出 (#tabFlamegraph)`** 标签页：内嵌 SVG 火焰图直观展示 `scheduler`、`s_trap_entry`、`sys_write` 与三个用户任务各自消耗的 CPU 周期比例；点击下载 `Perfetto Trace (.json)` 拖入 `ui.perfetto.dev` 可在时间轴上放大查看每一次时间片切换跨度！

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
3. 切换至中央面板 **`微架构流水线 & 前沿剖析 (#tabMicroarch)`**，查看底部 **多核 SMP MESI 侦听一致性矩阵**：清晰看到 `spinlock_word` 所在 64B 缓存行在 Hart 0 与 Hart 1 之间经历 `M <-> I` 状态交替与 `ping_pong_events` 计数增长！

### 9.4 自动评测准则与拓展思考
- **自动评分判定**：双核配置（`--harts 2`）下受锁保护计数与原子计数均严格等于 `200`，输出 `[PASS] Lab6: SMP Dual-Hart Atomic Spinlock Counter = 200 Verified!`。
- **拓展练习**：对比“直接 `amoswap` 紧密自旋”与“Test-and-Test-and-Set（先用普通 `lw` 在 `Shared` 状态只读轮询，观察到 `0` 后再发 `amoswap`）”两种锁实现下的 `MESI BusRdX` 总线事务次数差异！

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
3. 定量剖析 `-O0`、`-O1`、`-O2` 三档编译优化在三地址码（TAC IR）层与 RV64 汇编层对指令条数及真实模拟执行周期的消减效果。

### 11.2 理论背景与优化焦点
`kernel.sc` 专门构造了富含系统编译优化机会的诊断函数与哈希核验循环：
- 编译期地址常量表达式 `UART_THR = UART0_BASE + 0`、`LSR_THR_EMPTY = 1 << 5` 在 `-O1/-O2` 下被完全常量折叠；
- 结构体字段寻址 `ctx->passed_cnt` 与数组偏移在 `-O2` 跨块地址传播中被合并为单条带立即数偏移的 `lw/sw` 指令；
- 校验和计算中的 2 的幂次乘除与掩码运算经**强度削减**转换为单周期 `slli` / `srli` / `andi`，且无用中间临时变量被死代码消除（DCE）彻底裁剪。

### 11.3 `SimCore Studio` 与 CLI 编译对比实操步骤
1. 使用命令行对比 `-O0` 与 `-O2` 的中间表示与汇编产出：
   ```bash
   ./target/release/simcore cc labs/lab8_sysc_shell/kernel.sc -O0 --emit-ir --emit-asm
   ./target/release/simcore cc labs/lab8_sysc_shell/kernel.sc -O2 --emit-ir --emit-asm
   ```
2. 在 `SimCore Studio` 左侧切换至 **`SysC 编译器 (#tabSysC)`** 面板：切换 `-O0`、`-O1`、`-O2` 并点击 **`⚙ 编译 SysC 并加载`**，界面立即并排高亮展示 **优化前 TAC IR 指令数 vs 优化后 TAC IR 指令数、精简百分比及生成的 RV64IMAC 汇编代码**，点击运行即可验证优化前后串口输出与 `EXPECTED_HASH (0x2026A55A)` 100% 锁步等价！

### 11.4 自动评测准则与拓展思考
- **自动评分判定**：`SysC` 源码零错误编译汇编，裸机执行完成全部硬件 CSR 探针与内存哈希自检，输出 `[PASS] Lab8: SysC Optimizing Compiler Kernel Shell & Diagnostics Verified!` 且 `exit_code == 0`。

---

## 12. 教师自动化评测、差分防作弊与高阶拓展方案

为减轻百人规模教学班的实验批改负担并提升评测严谨度，SimCore 为授课教师与助教提供了三层自动化评测机制：

1. **秒级批量回归与 `DiffTest` 双重核验**：
   执行 `simcore lab --verify-all --difftest` 可在数秒内完成全部 8 个实验的编译/汇编、全系统执行、UART 通关标识核对、退出码检查以及快慢路径逐退休指令 `DiffTest` 等价性认证。
2. **基于 `SimProbe` 的非侵入式过程性评分**：
   传统仅检查串口输出字符串容易被学生硬编码 `puts("[PASS]...")` 绕过。助教可通过 `simcore-frontier::SimProbeVm` 在宿主侧挂载零侵入探针：例如在 `Lab 3` 中挂载 `OnPc(0xFFFF_FFC0_8000_0000)` 验证高半核入口确被执行；在 `Lab 4` 中挂载 `OnSyscall` 统计 `CounterMap` 确认 `SYS_WRITE (64)` 与 `SYS_YIELD (124)` 的真实触发频次；在 `Lab 6` 中验证双核均实际修改了共享内存行。
3. **基于 `FaultInjector` 的高阶内核韧性加分赛**：
   针对拔尖班学生，教师可启用 `simcore-trace::FaultInjector` 注入周期性虚假外部中断（`InjectSpuriousIrq`）或磁盘扇区比特翻转（`CorruptVirtioSector`），考核学生编写的 PLIC 驱动（是否正确处理 `claim == 0` 空中断）与块设备校验重试逻辑的工业级鲁棒性。

---

## 13. 学生常见内核缺陷排障实战图谱（Time-Travel + GDB RSP）

在历年操作系统实验教学中，初学者往往将超过 70% 的实验时间耗费在定位几类极具隐蔽性的底层系统缺陷上。本节总结八阶实验中最典型的 **8 类内核 Bug 模式**，并给出利用 **SimCore 时间旅行逆向调试** 与 **GDB RSP 逆向指令流** 的标准秒级诊断闭环。

### 13.1 八大典型实验缺陷与 SimCore 白盒排障对照表

| 关联实验 | 典型学生代码缺陷模式 | 传统模拟器（QEMU）表现 | SimCore 白盒排障与定位路径 |
| :--- | :--- | :--- | :--- |
| **Lab 1** | 忘记初始化 `sp` 或在子函数中覆盖 `ra` 后执行 `ret` | 跳入 `0x0000_0000` 触发访问异常静默卡死 | 点击 `⏪ 回退至上次Trap`，直接看到 `jalr zero, 0(ra)` 执行前 `ra == 0` 或指向自身造成死循环 |
| **Lab 2** | 同步 `ecall` 异常处理未给 `sepc` 加 4，或时钟中断误给 `sepc` 加 4 | 无限重复陷入同一条 `ecall`，或漏执行被抢占的用户态指令导致计算结果偶发偏差 | 在 Trap 日志核对连续两条记录的 `epc`；用 GDB 连接 `:1234` 执行 `reverse-stepi` (`$bs`) 检查 `sret` 前一瞬 `sepc` 写入值 |
| **Lab 3** | 在 Machine 态直接写 `satp` 以为分页已生效，或 S 态写 `satp` 前遗漏 `0x8000_0000` 恒等映射 | 前者高地址跳转直接报 `InstructionAccessFault`；后者写 `satp` 下一拍立刻死循环陷入 `stvec` | 右侧 **Sv39 页表面板** 实时标注生效特权级与合并映射表，一眼看出缺失 `0x8000_0000` 区间或当前仍处 `M` 态 |
| **Lab 3** | 修改内存中页表项后漏写 `sfence.vma` | 旧映射残留在 TLB 或译码缓存中引发不可复现的诡异跳转 | 查看硬件剖析面板中 `TLB Flush` 与 `DecodeCache Invalidations` 计数是否为 `0` |
| **Lab 4** | `s_trap_entry` 出口在恢复通用寄存器后忘记再次执行 `csrrw sp, sscratch, sp` | 第 1 次进入用户态正常，第 2 次系统调用将用户栈指针当作内核栈覆写代码段 | 利用 `Time-Travel` 倒退 10 步对比进出 `s_trap_entry` 前后的 `sp` 与 `sscratch` 对偶性 |
| **Lab 5** | VirtIO 读扇区请求忘记给第 1 个数据描述符设置 `VRING_DESC_F_WRITE (2)` | 设备拒绝向只读描述符做 DMA 写回，缓冲区全为 `0` 且状态字节返回 `IOERR` | 在内存查看器检视 `QueueDesc` 物理地址处的 16B 结构体 `flags` 字段与 `UsedRing` 返回值 |
| **Lab 6** | 从核 `hart1_entry` 误与主核共用同一个 `boot_stack_top` 栈顶地址 | 双核并发函数调用互相踩踏栈帧保存的 `ra`，随机跳飞崩溃 | 切换顶部 `Hart 0` 与 `Hart 1` 视图，立即发现两核 `sp (x2)` 落在同一 4KB 栈帧区间 |
| **Lab 8** | SysC 指针运算对 `u64* p` 手动多乘了一次 `* 8`（写成 `p + i * 8`） | 实际跨过 64 字节越界读写相邻全局变量 | 在 `#tabSysC` 打开 `-O0` TAC IR 视图，清晰看到前端已自动生成 `i * 8` 指针步长缩放指令 |

### 13.2 使用 `gdb-multiarch` 进行正向与时间旅行逆向联合调试示例

除浏览器工作台外，学生可使用熟悉的命令行 GDB 或 VS Code Native Debug 连接 `SimCore` 进行源码级与指令级逆向排障：

```bash
# 终端 1：启动 Lab 4 多任务内核的 GDB RSP 调试桩（监听 TCP 1234 端口）
./target/release/simcore gdb lab4_preempt_sched --port 1234

# 终端 2：使用 gdb-multiarch（或 riscv64-unknown-elf-gdb）接入
gdb-multiarch -q
(gdb) set architecture riscv:rv64
(gdb) target remote 127.0.0.1:1234
(gdb) info registers pc sp ra
(gdb) break *0x80000080          # 在内核陷阱入口或调度器设置硬件 PC 断点
(gdb) continue                   # 全速运行至断点暂停
(gdb) stepi 5                    # 正向单步推进 5 条指令观察上下文保存
(gdb) reverse-stepi              # 发送 RSP $bs 包，依托 4KB 脏页快照逆向倒退 1 条指令！
(gdb) x/8gx $sp                  # 无副作用检视当前栈帧中的保存寄存器字
```

---

## 14. 实验成绩量化评分矩阵与多课程衔接建议

### 14.1 单实验百分制推荐评分细则（供课程教学大纲直接采纳）

| 评价维度 | 分值权重 | 考核内容与验证手段 |
| :--- | :---: | :--- |
| **1. 基础功能通关（自动化评测）** | **50 分** | 通过 `simcore lab <id>` 验证：在规定 `max_cycles` 内正常退出（`exit_code == 0`），无未处理异常，UART 输出完全匹配标准验证标志 |
| **2. 锁步语义严谨性（`DiffTest`）** | **15 分** | 通过 `simcore lab <id> --difftest`：确保未依赖未初始化内存或非法特权级副作用，获得 `100% Lockstep Equivalence` 认证 |
| **3. 过程性行为审计（`SimProbe`）** | **15 分** | 助教脚本通过 `SimProbeVm` 核查关键内核函数调用次数、高半核 PC 覆盖、系统调用分布直方图与双核真实并发度 |
| **4. 微架构与性能剖析实验报告** | **20 分** | 学生提交导出的 **SVG 火焰图**、**Perfetto 时序截图** 或 **TAGE / RPT / MESI / TAC IR 定量对比分析报告**，解释底层硬件现象成因 |

### 14.2 面向不同专业课程的模块化裁剪组合方案

SimCore 的八阶实验既可作为一门 32 学时综合《计算机系统贯通实验》完整开设，也可按高校现有分科课程灵活拆解选配：

1. **《操作系统原理实验》（核心选配：Lab 1 + Lab 2 + Lab 3 + Lab 4 + Lab 5 + Lab 6）**：
   聚焦裸机引导、中断委托、Sv39 三级分页、多任务抢占调度、VirtIO 块设备 DMA 与多核 SMP 同步锁，完整覆盖现代微内核操作系统的五大支柱子系统。
2. **《计算机体系结构实验》（核心选配：Lab 1 + Lab 3 + Lab 6 + Lab 7）**：
   聚焦 RV64IMAC+RVC 指令编码、ASID-TLB 与多级缓存命中率、单发射 vs 双发射超标量冒险瀑布图、Seznec TAGE 分支预测 MPKI、Chen & Baer RPT 硬件预取污染率以及多核 MESI 伪共享调优。
3. **《编译原理课程设计》（核心选配：Lab 1 + Lab 7 + Lab 8）**：
   以 `simcore-compiler` 与 `Lab 8` 为蓝本，引导学生阅读并扩展 `SysC` 词法/语法分析器、在 `opt.rs` 中动手新增自定义 TAC IR 优化遍（如循环不变量外提 LICM 或公共子表达式消除 CSE），并直接在全系统模拟器上用真实周期计数检验编译优化收益。


---

## 附录：八阶实验源码文件、入口约定与评测命令速查表

| 实验编号与 ID | 核心源码路径 | 实验元数据配置 | 入口地址与核数 | 单实验一键评测与剖析推荐命令 |
| :--- | :--- | :--- | :---: | :--- |
| **`lab1_hello_uart`** | [`labs/lab1_hello_uart/kernel.S`](../labs/lab1_hello_uart/kernel.S) | [`lab.toml`](../labs/lab1_hello_uart/lab.toml) | `0x8000_0000` (1H) | `simcore lab lab1_hello_uart --difftest` |
| **`lab2_trap_timer`** | [`labs/lab2_trap_timer/kernel.S`](../labs/lab2_trap_timer/kernel.S) | [`lab.toml`](../labs/lab2_trap_timer/lab.toml) | `0x8000_0000` (1H) | `simcore lab lab2_trap_timer --difftest` |
| **`lab3_sv39_paging`** | [`labs/lab3_sv39_paging/kernel.S`](../labs/lab3_sv39_paging/kernel.S) | [`lab.toml`](../labs/lab3_sv39_paging/lab.toml) | `0x8000_0000` (1H) | `simcore serve --lab lab3_sv39_paging` |
| **`lab4_preempt_sched`** | [`labs/lab4_preempt_sched/kernel.S`](../labs/lab4_preempt_sched/kernel.S) | [`lab.toml`](../labs/lab4_preempt_sched/lab.toml) | `0x8000_0000` (1H) | `simcore run labs/lab4_preempt_sched/kernel.S --flamegraph lab4.svg --perfetto lab4.json` |
| **`lab5_virtio_blk`** | [`labs/lab5_virtio_blk/kernel.S`](../labs/lab5_virtio_blk/kernel.S) | [`lab.toml`](../labs/lab5_virtio_blk/lab.toml) | `0x8000_0000` (1H) | `simcore lab lab5_virtio_blk --difftest` |
| **`lab6_smp_spinlock`** | [`labs/lab6_smp_spinlock/kernel.S`](../labs/lab6_smp_spinlock/kernel.S) | [`lab.toml`](../labs/lab6_smp_spinlock/lab.toml) | `0x8000_0000` (2H) | `simcore run labs/lab6_smp_spinlock/kernel.S --harts 2 --difftest` |
| **`lab7_branch_locality`** | [`labs/lab7_branch_locality/kernel.S`](../labs/lab7_branch_locality/kernel.S) | [`lab.toml`](../labs/lab7_branch_locality/lab.toml) | `0x8000_0000` (1H) | `simcore run labs/lab7_branch_locality/kernel.S --kanata lab7.kanata` |
| **`lab8_sysc_shell`** | [`labs/lab8_sysc_shell/kernel.sc`](../labs/lab8_sysc_shell/kernel.sc) | [`lab.toml`](../labs/lab8_sysc_shell/lab.toml) | `0x8000_0000` (1H) | `simcore cc labs/lab8_sysc_shell/kernel.sc -O2 --emit-ir --emit-asm` |

> **提示**：每个实验子目录下均附有面向学生分步自学的独立说明文件（`labs/lab*/README.md`），可与本指导书配合用于课前预习、课堂白盒演示与课后扩展实验。
