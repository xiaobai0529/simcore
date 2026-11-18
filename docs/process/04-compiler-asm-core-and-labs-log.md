# 阶段八至十过程记录：SysC 优化编译器、双遍汇编与 ELF64 工具链、多核 SMP 核心引擎及八阶实验闭环

- **阶段编号**：Stage 08 – Stage 10
- **所属项目**：SimCore — 面向操作系统教学与全栈微架构剖析的 RISC-V 多核全系统模拟器
- **参赛队伍**：复旦大学 `SimCore`（`T2026102469913154`）
- **文档许可**：CC-BY-SA 4.0（详见根目录 `LICENSE-DOCS`）

---

## 1. 阶段研发概述

本阶段完成了 SimCore 编译工具链、多核全系统处理器核心与八阶跨学科实验课程体系的全面会师：

1. **`crates/simcore-compiler` + `labs/lab8_sysc_shell`**：纯标准库实现的 **SysC 系统级 C 子集优化交叉编译器**（支持 `-O0 / -O1 / -O2` 多级优化与裸机 OS 内建原语）及配套第八阶高级语言内核诊断实验；
2. **`crates/simcore-asm` + `labs/lab1..lab7`**：支持全套伪指令展开与重定位的**双遍 RV64IMAC+Priv 汇编器**、带符号表的 **`ELF64` 生成与解析器**，以及覆盖裸机串口、时钟中断、Sv39 虚存、抢占式多任务微内核、VirtIO 块驱动、双核 SMP 原子自旋锁与微架构局部性的前七阶教学实验；
3. **`crates/simcore-core`**：支持 `1..=8` 核并发轮转的 **RV64IMAC + Zicsr + Privileged 全系统执行引擎**，集成硬件级 Sv39 三级页表遍历器、内置 **SimSBI** 机器态固件、基本块译码缓存（Decode Cache）与时间旅行状态快照接口。

---

## 2. SysC 优化交叉编译器研发与边界缺陷修复（`simcore-compiler`）

### 2.1 四阶段可透视编译流水线

为让操作系统学习者直观理解高级语言内核代码如何映射至底层特权指令与栈帧布局，`simcore-compiler` 构建了全链路中间产物可导出的四级架构：

```mermaid
flowchart LR
    SRC["SysC 源码 (.sc)\n指针/结构体/MMIO与CSR原语"] --> FE["1. 词法/语法与语义类型检查\n自然对齐结构体偏移 & 指针步长缩放"]
    FE --> TAC["2. 三地址中间表示 (TAC IR)\n显式虚拟寄存器与基本块标签"]
    TAC --> OPT["3. 多遍 IR 优化器 (-O1/-O2)\n常量折叠传播 / 2^k 强度削减 / DCE"]
    OPT --> CG["4. RV64 代码生成与窥孔优化\n16B 对齐栈帧 + 寄存器前向活性校验"]
```

- **裸机系统级内建原语**：原生支持 `mmio_read8/32/64`、`mmio_write8/32/64`、`csr_read/write/set/clear`、`ecall(sysno, a0, a1, a2)` 与内联 `asm("...")` 直通，并在死代码消除（DCE）阶段将上述原语严格标记为具有硬件副作用（Volatile），防止被优化器误删。
- **指针算术与结构体内存布局**：语义分析器精确计算结构体字段自然对齐偏移（如 `Lab 8` 中 32 字节 `struct ShellContext` 与 16 字节 `struct DiagRecord`），并对 `ptr + k`、`ptr - k` 自动乘上 `sizeof(*ptr)`，对同类型指针相减自动整除元素字节宽度。

### 2.2 编译后端关键缺陷排查纪实

在严格执行 `-O0 == -O1 == -O2` 锁步运行等价性验证的过程中，团队定位并修复了两处极具代表性的编译器边界问题：

1. **2048 字节临界栈帧下的窥孔寄存器活性缺陷**：
   - *现象*：当函数局部变量与溢出槽对齐后的栈帧大小**恰好等于 `2048` 字节**时，超出了正立即数 `addi` 上界（`+2047`），函数序言生成序列为：
     ```asm
     li t6, 2048
     sub sp, sp, t6
     add s0, sp, t6
     ```
     由于 `-2048` 恰好落在 12 位有符号立即数下界（`-2048..=2047`）内，早期窥孔优化规则将 `li t6, 2048` 与 `sub sp, sp, t6` 折叠为单条 `addi sp, sp, -2048` 并删除了 `li t6, 2048`，导致紧随其后的 `add s0, sp, t6` 读取了未初始化的旧 `t6` 值，破坏帧指针 `s0`。
   - *修复*：在 `src/opt.rs` 中实现了完备的前向临时寄存器活性分析函数 `is_scratch_dead_after`（扫描后续指令直至该寄存器被覆写、遇到基本块标签或控制转移），仅当确认 `t6` 在后续路径中完全死亡时才允许消除 `li` 指令，并新增精确命中 2048 字节栈帧的锁步回归测试。
2. **字符串字面量内 `#` 号注释剥离干扰**：
   - *现象*：在开发 `labs/lab8_sysc_shell/kernel.sc` 嵌入式诊断 Shell 提示符 `"[SysC-Shell]# "` 时，汇编窥孔扫描器若简单按 `#` 截断行尾注释，会误将双引号字符串内的 `#` 当作注释起点。
   - *修复*：将 `strip_asm_comment` 升级为感知双引号与反斜杠转义的有限状态扫描器，确保任意包含 `#`、`;` 的 `.asciz` 字符串字面量完整保留。

---

## 3. 双遍汇编器、ELF64 工具链与八阶实验课程（`simcore-asm` + `labs/`）

### 3.1 64 位伪指令展开与双向 ELF64 符号链路

- **任意 64 位立即数 `li` 合成算法**：RV64 下加载超出 32 位有符号范围的 64 位常量（如 Sv39 高半核虚拟基址 `0xFFFF_FFC0_8000_0000` 或 `satp` 模式掩码 `0x8000_0000_0000_0000`）需要精细处理 `lui` 与 `addi`/`addiw` 的第 11 位符号扩展进位补偿。`expand_li` 实现了递归分解移位累加算法，并通过 28 组边界掩码常量的模拟执行校验确保位级精确。
- **兼容 SysC 与手写内核的重定位系统**：完整支持 `%hi(sym)`、`%lo(sym)`、`%pcrel_hi(sym)`、`%pcrel_lo(label)` 以及内核汇编高频使用的方向性数字局部标签（`1:`、`1b` 向后引用、`1f` 向前引用）。
- **原生 ELF64 构建与解析**：`build_elf64` 将汇编生成的段数据与全局/局部标签直接封装为带 `.symtab` 与 `.strtab` 节的标准小端序 `ET_EXEC` `ELF64`（`EM_RISCV = 243`）文件；`parse_elf64` 则支持反向解析内部或外部交叉编译器生成的 `ELF64` 镜像，使剖析器火焰图与 GDB 桩天然获得函数符号表。

### 3.2 八阶贯通式教学实验验证矩阵

`labs/` 目录下的八个实验形成了从底层驱动到多核微架构与高级语言编译的完整阶梯：
- **Lab 1 (`lab1_hello_uart`)**：栈初始化、16550A 串口轮询输出与 SimSBI SRST 关机；
- **Lab 2 (`lab2_trap_timer`)**：M 态时钟中断处理、中断/异常委托与 S 态 `ecall` 往返验证；
- **Lab 3 (`lab3_sv39_paging`)**：M->S 态降权、构建三级页表同时映射恒等地址与高半核虚拟地址 `0xFFFF_FFC0_8000_xxxx` 并成功跨虚存跳转；
- **Lab 4 (`lab4_preempt_sched`)**：三任务 SimOS 微内核，验证 PCB 上下文切换（`swtch`）、时钟抢占调度与系统调用分发；
- **Lab 5 (`lab5_virtio_blk`)**：配置三段式 Split Virtqueue 完成第 0 扇区 DMA 写入、读回与逐字节校验和验证；
- **Lab 6 (`lab6_smp_spinlock`)**：主核经 SimSBI HSM `sbi_hart_start` 唤醒从核，双核通过 `amoswap.w.aq/rl` 自旋锁与原子指令并发累加共享变量各 100 次，精确验证最终结果 `200`；
- **Lab 7 (`lab7_branch_locality`)**：构造规律/伪随机分支与行优先/跨行步长访存负载，驱动分支预测与缓存局部性量化对比；
- **Lab 8 (`lab8_sysc_shell`)**：由 SysC 高级语言编写并编译运行的内核诊断与校验和 Shell，验证 `-O0 / -O1 / -O2` 优化收益与硬件 CSR/UART 原语协同。

---

## 4. 多核 SMP 全系统引擎与译码缓存一致性（`simcore-core`）

### 4.1 多核 Hart 调度、Sv39 跨页取指与内置 SimSBI

- **Sv39 全特性硬件页表遍历（`mmu.rs`）**：完整支持 `4KiB` 标准页、`2MiB` 二级超级页与 `1GiB` 一级大页（严格校验超级页低位 PPN 对齐准则，未对齐立即触发缺页异常），处理 `sstatus.SUM`、`sstatus.MXR` 与 `mstatus.MPRV` 修改特权级访存，并专门支持**跨 4KiB 虚拟页边界的 32 位指令双半字拆分取指**（当指令前半字位于页末 `0x...FFE`、后半字跨越至下一页且下一页缺页时，精确将 `stval` 设为下一页起始虚拟地址）。
- **零外部固件依赖的 `SimSBI`（`sbi.rs`）**：当 `enable_sbi = true` 时，监管态（S-mode）内核无需预先加载数兆字节的外部 OpenSBI 二进制，即可直接发起标准 SBI `ecall` 调用（涵盖 `TIME` 定时器设置、`IPI` 核间软件中断、`RFENCE` 远端刷新、`HSM` 多核动态唤醒与状态查询、`SRST` 系统复位及 `DBCN` 调试控制台）。

### 4.2 多核 SMP 下 `DecodeCache` 槽位碰撞缺陷排查纪实

在双核并发压测阶段，验证流程捕获并修复了一处关键的多核微架构状态隔离缺陷：
- *问题根因*：`DecodeCache` 采用以 `(paddr >> 2) & (NUM_SLOTS - 1)` 索引的直接映射表。当 Hart 0 执行 `0x8000_0000` 处的基本块（映射至 `slot 0`）并持有一个未执行完的多指令游标 `BlockCursor` 时，若同一轮次中 Hart 1 恰好执行 `0x8000_1000` 处的基本块（同样哈希至 `slot 0`），Hart 1 会用新基本块覆盖 `slot 0`。由于全局失效代数 `epoch` 并未因替换而递增，下一拍 Hart 0 继续沿 `BlockCursor` 取指时，若仅核对 `(slot, epoch)`，便会错误读取 Hart 1 在 `0x8000_1000` 处的指令！
- *修复与验证*：在每核私有的 `BlockCursor` 中新增 `block_start_paddr: u64` 字段，并在 `DecodeCache::try_step_cursor` 中强制校验 `slot_block.start_paddr == cursor.block_start_paddr`；一旦发生跨核同槽替换立即平滑回退至标准取指重建路径。新增双核同槽碰撞锁步回归测试，严格证明 `enable_decode_cache = true` 与 `false` 在双核高强度碰撞下的寄存器、周期数与退休指令数 100% 一致。

---

## 5. 阶段验证汇总

| 模块与实验资产 | 验证方式 (`-D warnings` 零警告门禁) | 结果 |
| :--- | :--- | :--- |
| `crates/simcore-compiler` + `labs/lab8_sysc_shell` | 单元测试 + `lab8_compile` `-O0/-O1/-O2` 锁步执行集成测试 | **39 / 39 通过** |
| `crates/simcore-asm` + `labs/lab1..lab7` | 伪指令/重定位/ELF64 单测 + 七阶实验全量汇编与解码测试 | **32 / 32 通过** |
| `crates/simcore-core` | 特权级切换、Sv39 虚存、SimSBI 多核原子争用与译码缓存锁步测试 | **31 / 31 通过** |
