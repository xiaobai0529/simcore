# SimOS v1.0 — 面向 SimCore 全栈白盒剖析的旗舰 RISC-V 微内核与系统应用套件

> **复旦大学 `SimCore` 团队（`T2026102469913154`）· 操作系统设计赛全栈系统软件示范工程**

`SimOS v1.0` 是构建于 [`SimCore`](../README.md) 多核 RISC-V 全系统模拟器与自研 `SysC` 优化编译工具链之上的**独立旗舰迷你操作系统内核与裸机系统级应用套件**。它在经典的十阶递进式实验（`labs/lab1..lab10`）之上，将 **M/S/U 三特权级安全引导、16 项硬件 PMP、Sv39 三级虚拟内存、RVA23 `Sstc` 零 M 态陷入时钟抢占、Goldfish RTC 实时钟、POSIX 风格系统调用分发、`SimFS` 确定性块设备文件系统** 以及 **三大 `SysC -O3 (RVA23)` 系统性能/安全/内存管理剖析负载** 融为一体，无需任何外部交叉 GCC 工具链即可在 `simcore` 中一键编译、运行、时间旅行逆向调试与微架构透视。

---

## 组件元数据与目录拓扑

| 属性维度 | 详细规格 |
| :--- | :--- |
| **所属系统平台** | 复旦大学 `SimCore`（队伍 ID：`T2026102469913154`） |
| **目标指令集与特权架构** | `RV64IMACSU` + **RVA23 (`Zba` / `Zbb` / `Zicond` / `Sstc`)** + `Zicsr` + `Zifencei` |
| **虚拟内存与物理隔离** | `Sv39` 三级分页（`MODE=8, ASID=1`）+ `sstatus.SUM` 跨态门控 + 16 项硬件 `PMP` |
| **存储与外设映射** | `UART0` (`0x1000_0000`)、`VirtIO-Blk` (`0x1000_1000`)、`Goldfish RTC` (`0x0010_1000`)、`SimSBI v1.0` |
| **配套文件系统规范** | `SimFS v1`（512B 扇区对齐、魔数 `0x53494D46` `"SIMF"`、64B 定长 Inode、IEEE 802.3 CRC-32） |
| **开源许可声明** | 源码遵循 [`MulanPSL-2.0 / Apache-2.0`](../LICENSE)，文档遵循 [`CC-BY-SA 4.0`](../LICENSE-DOCS) |

### `simos/` 目录结构与模块清单

```text
simos/
├── README.md                        # SimOS v1.0 架构说明书、SimFS 磁盘规范与全模态观测指南（本文档）
├── simos.toml                       # SimOS v1.0 内核与三大 SysC 系统应用自动化配置清单
├── kernel/
│   └── simos_v1.S                   # SimOS v1.0 旗舰微内核源码（M/S/U + PMP + Sv39 + Sstc + RTC + Syscall）
├── apps/
│   ├── matrix_roofline.sc           # [SysC 应用 1] 8x8 朴素 vs 分块矩阵乘法局部性与 Roofline 剖析负载
│   ├── rva23_crypto_hash.sc         # [SysC 应用 2] RVA23 无分支恒定时间 SipHash-2-4 与 FNV-1a 消息认证自检
│   └── buddy_alloc_sim.sc           # [SysC 应用 3] 64 页帧物理内存位图与异或伙伴分配器（含 CoW 引用计数）
└── tools/
    └── mkfs_simfs.py                # 零依赖 Python 3 确定性 SimFS 512B 扇区 VirtIO 磁盘镜像构建与校验器
```

| 模块路径 | 语言 / 工具链 | 核心工程职责 | 通关自检横幅 |
| :--- | :---: | :--- | :--- |
| [`simos.toml`](simos.toml) | TOML 清单 | 定义内核入口、内存映射、系统调用号与配套应用元数据 | — |
| [`kernel/simos_v1.S`](kernel/simos_v1.S) | `simcore-asm` (RV64) | 集成 PMP、Sv39 高半核+U 态隔离、`Sstc` 抢占、RTC 与系统调用微内核 | `[PASS] SimOS v1.0: Integrated Sv39 + Sstc + RTC + U-Mode Syscall Kernel Verified!` |
| [`apps/matrix_roofline.sc`](apps/matrix_roofline.sc) | `SysC -O3 (RVA23)` | 对比 `Naive-IJK` / `Blocked-4x4` / `Blocked-2x2` / `Streaming-IKJ` 算术强度与缓存复用 | `[PASS] SimOS App matrix_roofline: Verified!` |
| [`apps/rva23_crypto_hash.sc`](apps/rva23_crypto_hash.sc) | `SysC -O3 (RVA23)` | 演示 `Zbb (rev8/cpop/clz)`、`Zicond` 无分支三元选择与 `Zba (sh3add)` 密码学哈希 | `[PASS] SimOS App rva23_crypto_hash: Verified!` |
| [`apps/buddy_alloc_sim.sc`](apps/buddy_alloc_sim.sc) | `SysC -O3 (RVA23)` | 64 页帧（256 KiB）Order `0..6` 异或伙伴系统、硬件位图加速与 CoW 引用计数审计 | `[PASS] SimOS App buddy_alloc_sim: Verified!` |
| [`tools/mkfs_simfs.py`](tools/mkfs_simfs.py) | Python 3 标准库 | 构建与校验 512B 扇区确定性 `SimFS` 镜像（支持 `--verify` 与 `--selftest`） | `[PASS] mkfs_simfs.py --selftest: all 5 suites verified ...` |

---

## 一、`SimOS v1.0` 微内核全栈架构设计

[`kernel/simos_v1.S`](kernel/simos_v1.S) 在单文件内完整实现了现代 RISC-V 操作系统从机器态固件加电到用户态受控系统调用退出的全生命周期闭环：

```mermaid
flowchart TB
    subgraph U_MODE["U-Mode 受控用户态诊断进程 (VPN[2]=1, U=1 地址空间隔离)"]
        UTASK["U-Mode 诊断任务 @ VA 0x4000_0000 (独立用户栈 sp = 0x4000_3000)"]
        UVDSO["用户数据与共享遥测页 @ VA 0x4000_1000 (R/W/U)"]
    end

    subgraph S_MODE["S-Mode 微内核核心子系统 (Sv39 MODE=8, ASID=1, 高半核 0xFFFF_FFC0_8000_0000)"]
        BOOT_S["S-Mode 内核初始化 (s_kernel_entry + Goldfish RTC 启动时间戳采集)"]
        SV39["Sv39 三级页表管理器 (内核恒等/高半核双映射 + MMIO + U 态隔离页)"]
        TRAP["统一陷阱分发器 (s_trap_entry: 272B TrapFrame 上下文保存与恢复)"]
        SYSCALL["系统调用服务层 (SYS_WRITE=64 | SYS_GETTIME=169 | SYS_GETPID=172 | SYS_EXIT=93)"]
        SUM_GATE["跨态安全拷贝门控 (sstatus.SUM 按需开启与地址边界校验)"]
        SSTC["RVA23 Sstc 零 M 陷入时钟抢占 (直写 CSR stimecmp 0x14D, M 态陷入 = 0)"]
        PCB["进程控制块 PCB (PID=1, 运行状态机, Tick 计数, Syscall 审计计数)"]
    end

    subgraph M_MODE["M-Mode 硬件安全基座与固件接口层 (_start @ PA 0x8000_0000)"]
        PMP["16 项硬件 PMP 授权 (Entry 0 全空间 64-bit NAPOT R/W/X)"]
        DELEG["特权委托与扩展使能 (menvcfg.STCE=1 | medeleg | mideleg | mcounteren)"]
        SBI["SimSBI v1.0 固件服务 (SRST EID=0x53525354 干净停机)"]
    end

    subgraph HW_MMIO["SimCore QEMU-virt 兼容物理内存与外设总线层"]
        RTC["Goldfish RTC 实时钟 @ 0x0010_1000 (TIME_LOW / TIME_HIGH 64-bit ns)"]
        UART["NS16550A UART0 控制台 @ 0x1000_0000 (LSR 轮询与 THR 字节流输出)"]
        VIRTIO["VirtIO-MMIO v2 块设备 @ 0x1000_1000 (承载 512B 扇区 SimFS 镜像)"]
    end

    PMP --> DELEG
    DELEG -->|"mret 降权"| BOOT_S
    BOOT_S --> RTC
    BOOT_S --> SV39
    SV39 -->|"satp 启用 + sfence.vma"| SSTC
    SSTC -->|"sret 进入用户态"| UTASK
    UTASK -->|"ecall / S-Timer IRQ"| TRAP
    TRAP --> SYSCALL
    TRAP --> SSTC
    SYSCALL --> SUM_GATE
    SUM_GATE --> UVDSO
    SYSCALL --> PCB
    SYSCALL --> UART
    SYSCALL --> RTC
    SYSCALL -->|"SYS_EXIT 审计通过"| SBI
```

### 1. 微内核五阶段执行流水线

1. **阶段一：M-Mode 硬件安全边界与 RVA23 `Sstc` 授权（`_start`）**
   - 多核保护：读取 `mhartid`，主核 `Hart 0` 执行内核初始化，其余从核安全进入 `wfi` 低功耗等待。
   - 物理内存保护（PMP）：设置 `pmpaddr0 = -1`、`pmpcfg0 = 0x1F`（全 64 位物理地址空间 `NAPOT | R | W | X`），确保降权至 S/U 态后硬件 PMP 检查畅通。
   - RVA23 `Sstc` 与委托：置位 `menvcfg.STCE`（`CSR 0x30a` Bit 63），允许 S 态直接读写 `stimecmp`（`CSR 0x14d`）；配置 `medeleg` 与 `mideleg` 将 U 态系统调用、缺页异常与监管态时钟/软件/外部中断全部委托至 S 态处理，随后执行 `mret` 降权进入 `s_kernel_entry`。
2. **阶段二：`Goldfish RTC` 墙钟时间采集与启动横幅输出**
   - 严格遵循 `Goldfish RTC`（`0x0010_1000`）硬件锁存协议：先读取 `TIME_LOW`（`+0x00`）触发高 32 位锁存，再读取 `TIME_HIGH`（`+0x04`）拼装 64 位纳秒级启动墙钟时间戳，并通过 `UART0` 输出 `[SimOS v1.0] Booting on SimCore RV64...`。
3. **阶段三：`Sv39` 三级页表构建与高半核虚存激活**
   - 构建 `L2 -> L1 -> L0` 三级 4 KiB 页表，同时建立内核恒等映射（`0x8000_0000`）、高半核虚拟别名（`0xFFFF_FFC0_8000_0000`）、外设 MMIO 映射（`U=0`，防止用户态越权直写串口或时钟）以及 `VPN[2]=1` 的 U 态隔离段（`0x4000_0000..0x4000_3000`，`U=1`）。
   - 写入 `satp`（`MODE=8` Sv39，`ASID=1`）并执行 `sfence.vma` 刷新快表。
4. **阶段四：`Sstc` 零陷入时钟抢占与 U 态系统调用分发**
   - S 态直接编程 `stimecmp = time + SSTC_QUANTUM (320)` 开启监管态硬件定时器，在无需任何 `M-Mode` SBI 转发陷入（全程 **M 态陷入次数 = 0**）的前提下实现时钟中断抢占。
   - 初始化 `PID = 1` 的进程控制块（`PCB`）与 272 字节 `TrapFrame`，通过 `sret` 进入 `0x4000_0000` 执行用户态任务。
   - 当 U 态发起 `ecall` 或触发 `S-Timer` 中断时，`s_trap_entry` 保存全部 31 个通用寄存器及 `sepc`/`sstatus`，在校验用户指针位于 `[0x4000_0000, 0x4000_3000)` 后临时置位 `sstatus.SUM` 完成安全跨态读写，处理完毕后清除 `SUM` 位并返回用户态。
5. **阶段五：全子系统不变量自检与 `SimSBI SRST` 关机**
   - 在 `SYS_EXIT(93)` 中核验任务退出码、`Sstc` 定时中断触发计数、系统调用累计次数与 RTC 单调性，输出通关标志并通过 `SimSBI SRST`（`a7 = 0x53525354, a6 = 0, a0 = 0`）干净停机。

### 2. `SimOS v1.0` Sv39 虚拟内存地址空间映射表

| 虚拟地址区间 (`VA`) | 物理地址区间 (`PA`) | Sv39 索引 (`VPN[2]`) | 页表权限标志 | 归属特权级与功能说明 |
| :--- | :--- | :---: | :---: | :--- |
| `0x0000_0000_0010_1000` | `0x0010_1000` (`4 KiB`) | `0` | `R\|W\|A\|D\|V` (`0xC7`) | **S-Mode MMIO**：`Goldfish RTC` 64 位纳秒实时钟寄存器窗 |
| `0x0000_0000_1000_0000` | `0x1000_0000` (`4 KiB`) | `0` | `R\|W\|A\|D\|V` (`0xC7`) | **S-Mode MMIO**：`NS16550A UART0` 控制台串口寄存器窗 |
| `0x0000_0000_4000_0000` | 内核分配物理代码页 | `1` | `R\|X\|U\|A\|V` (`0x5B`) | **U-Mode 代码段**：受控用户诊断程序只读可执行页（禁止写） |
| `0x0000_0000_4000_1000` | 内核分配物理数据页 | `1` | `R\|W\|U\|A\|D\|V` (`0xDF`) | **U-Mode 数据段**：用户读写缓冲区与系统调用时间戳回写页（禁止执行 W^X） |
| `0x0000_0000_4000_2000` | 内核分配物理用户栈页 | `1` | `R\|W\|U\|A\|D\|V` (`0xDF`) | **U-Mode 用户栈**：4 KiB 独立栈空间（初始 `sp = 0x4000_3000`） |
| `0x0000_0000_8000_0000` | `0x8000_0000` (`DRAM`) | `2` | `R\|W\|X\|G\|A\|D\|V` (`0xEF`) | **S-Mode 恒等映射**：微内核代码、只读数据、页表池与内核栈 |
| `0xFFFF_FFC0_8000_0000` | `0x8000_0000` (`DRAM`) | `258` | `R\|W\|X\|G\|A\|D\|V` (`0xEF`) | **S-Mode 高半核别名**：标准 canonical 高地址内核镜像映射 |

### 3. 系统调用 ABI 契约表（Linux / RISC-V 64 兼容号）

| 系统调用名 | 调用号 (`a7`) | 输入参数 (`a0..a2`) | 返回值 (`a0`) | 内核安全检查与行为说明 |
| :--- | :---: | :--- | :--- | :--- |
| `SYS_WRITE` | `64` | `a0=fd(1)`, `a1=user_buf_va`, `a2=len` | 实际写入字节数（或 `-1`） | 校验 `[buf, buf+len)` 严格落于 U 态地址窗，受控开启 `sstatus.SUM` 逐字节输出至 `UART0` |
| `SYS_GETTIME` | `169` | `a0=user_u64_ptr`（可选非零） | 64 位实时钟纳秒值 | 通过 Sv39 MMIO 读取 `Goldfish RTC`，若 `a0 != 0` 则经 `SUM` 门控写回用户空间指针 |
| `SYS_GETPID` | `172` | 无 | 当前任务 `PID`（`1`） | 从 S 态当前活动 `PCB` 结构体偏移 `+8` (`PCB_PID`) 读取进程号 |
| `SYS_EXIT` | `93` | `a0=exit_status` | 不返回（转入内核终态审计） | 更新 `PCB_STATE = TASK_EXITED`，验证 `Sstc` 抢占计数与系统调用链后调用 `SimSBI SRST` 停机 |

---

## 二、`SimFS v1` 确定性磁盘布局与镜像构建工具

为支撑 `VirtIO-MMIO v2` 块设备（`VIRTIO0_BASE = 0x1000_1000`，扇区大小 `512 B`）上的操作系统文件加载与教学实验，[`tools/mkfs_simfs.py`](tools/mkfs_simfs.py) 实现了一套**零外部依赖、零宿主时间戳干扰、100% 比特级确定性（Bit-for-Bit Deterministic）**的扁平索引文件系统 **`SimFS v1`**。任何两台运行不同操作系统（openEuler / Linux / Windows / macOS）的主机对相同输入文件打包，生成的 `.img` 镜像具有完全一致的 SHA-256 摘要，完美契合 `SimCore` 的 `DiffTest` 锁步验证与 `Time-Travel` 快照回放需求。

### 1. `SimFS v1` 磁盘扇区拓扑图

```mermaid
flowchart LR
    subgraph DISK["SimFS v1 确定性 VirtIO 磁盘镜像 (小端序 Little-Endian, 512B 扇区对齐)"]
        direction LR
        S0["Sector 0 (0x0000..0x01FF): Superblock 超级块 (magic=0x53494D46 SIMF, version=1, CRC-32)"]
        S1["Sector 1 (0x0200..0x03FF): Inode Table 索引节点表 (8 x 64B 定长条目 = 512B)"]
        S2["Sector 2..K (0x0400..): File #0 连续数据块 (尾扇区不足部分补 0x00)"]
        S3["Sector K+1..M: File #1..#N 连续数据块 (每文件独立 IEEE CRC-32 保护)"]
        SF["Sector M+1..Total-1: 未分配空闲扇区 (全零填充, 默认总容量 >= 128 扇区 / 64 KiB)"]
    end

    S0 --> S1
    S1 --> S2
    S2 --> S3
    S3 --> SF
```

### 2. Sector 0：超级块（Superblock，偏移 `0x0000..0x01FF`，共 512 Bytes）

| 字节偏移 | 字段名称 | 数据类型（小端序） | 固定值 / 约束范围 | 字段语义说明 |
| :---: | :--- | :---: | :--- | :--- |
| `+0x00` | `magic` | `u32` (`<I`) | `0x53494D46` | `SimFS` 魔数常量（ASCII 十六进制对应 `"SIMF"`，RV64 `lwu` 直接读取验证） |
| `+0x04` | `version` | `u32` (`<I`) | `1` | 文件系统磁盘格式版本号（当前固定为 `1`） |
| `+0x08` | `total_sectors` | `u32` (`<I`) | `>= 2`（默认 `>= 128`） | 磁盘镜像总 512B 扇区数（`128` 扇区对应 `VirtioBlk` 默认 `64 KiB` 容量） |
| `+0x0C` | `inode_count` | `u32` (`<I`) | `0 .. 8` | Sector 1 中有效活动文件的 Inode 数量 |
| `+0x10` | `sector_size` | `u32` (`<I`) | `512` | 硬件块扇区字节数（与 VirtIO 规范一致） |
| `+0x14` | `inode_table_sector` | `u32` (`<I`) | `1` | 索引节点表所在扇区号 |
| `+0x18` | `data_start_sector` | `u32` (`<I`) | `2` | 文件数据区起始扇区号 |
| `+0x1C` | `max_inodes` | `u32` (`<I`) | `8` | 单扇区索引节点表最大容量（`512 / 64 = 8`） |
| `+0x20` | `volume_label` | `u8[16]` (`16s`) | 默认 `"SIMOS_SIMFS_V1\0\0"` | NUL 结尾并零填充的 UTF-8 卷标字符串（最长 15 字节正文） |
| `+0x30` | `used_sectors` | `u32` (`<I`) | `2 + sum(sector_count)` | 已分配扇区总数（含超级块与 Inode 表占用的前 2 个扇区） |
| `+0x34` | `superblock_crc32` | `u32` (`<I`) | IEEE 802.3 CRC-32 | 覆盖超级块前 `52` 字节（`[0x00..0x34)`）的无符号 CRC-32 头部校验码 |
| `+0x38` | `reserved` | `u8[456]` | 全 `0x00` | 超级块保留区，校验器强制审计全零以杜绝宿主机脏内存残留 |

### 3. Sector 1：索引节点表（Inode Table，偏移 `0x0200..0x03FF`，`8 × 64B = 512 Bytes`）

每个文件对应一个自然对齐的 **64 字节（`0x40 B`）** 定长条目，内核与 `SysC` 程序可直接通过结构体数组映射读取：

| 条目内偏移 | 字段名称 | 数据类型（小端序） | 字节长度 | 字段语义与完整性不变量 |
| :---: | :--- | :---: | :---: | :--- |
| `+0x00` | `name` | `u8[32]` (`32s`) | `32 B` | NUL 结尾且尾部全零填充的 UTF-8 文件名（最长 `31` 字节，禁止包含 `/` 或 `\`） |
| `+0x20` | `start_sector` | `u32` (`<I`) | `4 B` | 文件数据起始扇区号（`>= 2`，按文件顺序紧凑连续分配，无重叠空洞） |
| `+0x24` | `size_bytes` | `u32` (`<I`) | `4 B` | 文件真实逻辑字节长度（允许 `0` 字节空文件） |
| `+0x28` | `crc32` | `u32` (`<I`) | `4 B` | 对精确 `size_bytes` 文件内容计算的 **IEEE 802.3 CRC-32**（多项式 `0xEDB88320`） |
| `+0x2C` | `sector_count` | `u32` (`<I`) | `4 B` | 占用的连续 512B 扇区数 `ceil(size_bytes / 512)` |
| `+0x30` | `flags` | `u32` (`<I`) | `4 B` | 属性位掩码：`0x01=VALID`、`0x02=EXEC`（`.elf/.S/.sc`）、`0x04=TEXT`（合法 UTF-8） |
| `+0x34` | `reserved` | `u8[12]` | `12 B` | 保留对齐字段（强制全 `0x00`）；未使用的槽位 `idx >= inode_count` 整块 64B 全零 |

在 `SysC` 中可直接声明对应的零拷贝解析结构体：

```c
struct SimFsInode {
    u8  name[32];       // +0x00: NUL 结尾文件名
    u32 start_sector;   // +0x20: 起始 512B 扇区号 (>= 2)
    u32 size_bytes;     // +0x24: 精确字节大小
    u32 crc32;          // +0x28: IEEE 802.3 CRC-32 校验值
    u32 sector_count;   // +0x2C: 连续占用扇区数
    u32 flags;          // +0x30: VALID(1) | EXEC(2) | TEXT(4)
    u32 reserved0;      // +0x34..+0x40: 12B 对齐保留区
    u32 reserved1;
    u32 reserved2;
};
```

### 4. `mkfs_simfs.py` 工具使用指南

```bash
# 1) 运行内置五合一确定性布局、CRC-32 标准向量与防篡改负向自检套件（返回码 0）
python simos/tools/mkfs_simfs.py --selftest

# 2) 将 SimOS 配置清单与三大 SysC 系统应用源码打包为 64 KiB (128 扇区) 确定性 VirtIO 镜像
python simos/tools/mkfs_simfs.py -o target/simos_disk.img \
    simos/simos.toml \
    simos/apps/matrix_roofline.sc \
    simos/apps/rva23_crypto_hash.sc \
    simos/apps/buddy_alloc_sim.sc \
    --label SIMOS_V1_DISK

# 3) 对磁盘镜像执行严格的超级块、64B Inode 表、扇区连续性与逐文件 CRC-32 完整性审计
python simos/tools/mkfs_simfs.py --verify target/simos_disk.img

# 4) 输出机器可读的 JSON 审计报告（便于自动化评分脚本集成）或解包提取全部文件
python simos/tools/mkfs_simfs.py --verify target/simos_disk.img --json
python simos/tools/mkfs_simfs.py --extract target/simos_disk.img --out-dir target/simfs_extracted
```

---

## 三、三大 `SysC` 系统级应用剖析套件

`simos/apps/` 下的三个裸机系统级应用全部采用 `SimCore` 自研高级系统语言 **`SysC`**（`crates/simcore-compiler`）编写，覆盖**计算密集型访存优化、现代 RVA23 密码学安全原语、操作系统内核物理内存分配器**三大核心领域：

| 应用标识与源码路径 | 核心交叉学科主题 | 激活的 `SysC -O3 (RVA23)` 关键特性 | 硬件 HPM 与观测看点 |
| :--- | :--- | :--- | :--- |
| [`apps/matrix_roofline.sc`](apps/matrix_roofline.sc) | **分块矩阵乘法与缓存局部性剖析** | `Zba` `sh3add`（64 位数组单周期变址乘加）、2 的幂移位强度削减、局部 `CSE` | 对比 `Naive-IJK` / `Blocked-4x4` / `Blocked-2x2` / `Streaming-IKJ` 的 IPC、L1 命中率与 **Berkeley Roofline** 算术强度迁移 |
| [`apps/rva23_crypto_hash.sc`](apps/rva23_crypto_hash.sc) | **恒定时间密码学哈希与侧信道防御** | `Zbb` `rev8` / `cpop` / `clz`、**`Zicond` 无分支三元选择 (`czero.eqz + czero.nez + or`)**、`Zba` `sh3add` | 验证 IETF `FNV-1a` KAT 向量与 `SipHash-2-4` MAC、零秘密相关条件跳转指令、篡改前后雪崩位翻转距离（`~32/64 bits`） |
| [`apps/buddy_alloc_sim.sc`](apps/buddy_alloc_sim.sc) | **物理页帧伙伴系统与 CoW 引用计数** | 自然对齐嵌套 `struct` 寻址、`Zbb` `cpop`（已用页审计）/`ctz`（最低空闲帧扫描）/`clz`、`Zba` 结构体数组索引 | 在 `0x8010_0000` 真实 `256 KiB` DRAM 池管理 64 个 4 KiB 页帧（Order `0..6`），验证异或伙伴分裂/合并守恒、CoW 共享计数与 Canary 防越界 |

### 1. 应用一：[`apps/matrix_roofline.sc`](apps/matrix_roofline.sc) — 分块 GEMM 与 Roofline 算术强度剖析
- **算法设计**：在 `8×8` 稠密 64 位整数矩阵（单矩阵 `512 B = 8` 条 `64 B` 缓存行，共 `1,024` 次乘加运算）上依次运行四种访存模式迥异的算子：`Naive-IJK`（内层沿列跨 `64 B` 步长访存）、`Blocked-4x4`、`Blocked-2x2`（寄存器与 L1 子块复用）以及 `Streaming-IKJ`（步长为 1 的顺序流式读写）。
- **自检闭环**：实时读取 `mcycle` (`0xB00`) 与 `minstret` (`0xB02`) 硬件计数器统计千倍定点 IPC，逐元素比对全部 `64` 个输出单元、主对角线迹 $\mathrm{Tr}(C)$ 与 64 位 FNV-1a 校验和完全一致后输出 `[PASS] SimOS App matrix_roofline: Verified!`。

### 2. 应用二：[`apps/rva23_crypto_hash.sc`](apps/rva23_crypto_hash.sc) — RVA23 无分支恒定时间密码学认证自检
- **编译与微架构协同**：传统 C 代码中的密钥/掩码条件选择 `cond ? a : b` 会编译为条件分支指令，不仅在伪随机密码学比特流上引发严重的分支预测失误冲刷，还会向攻击者暴露分支预测器时序侧信道。在 `SysC -O3` 下，三元表达式被自动转换为 RVA23 **`Zicond` 无分支指令序列（`czero.eqz` + `czero.nez` + `or`）**，配合 `Zbb` 单周期字节序反转 `rev8` 与置位计数 `cpop`，实现真正的恒定时间（Constant-Time）执行。
- **自检闭环**：依次执行 IETF `FNV-1a` 标准测试向量 `"foobar"`（`0x85944171f73967e8`）、`SipHash-2-4` 消息认证、无分支轮密钥扰动以及单比特篡改雪崩效应审计（`cpop(tag0 ^ tag1)`），全部通过后输出 `[PASS] SimOS App rva23_crypto_hash: Verified!`。

### 3. 应用三：[`apps/buddy_alloc_sim.sc`](apps/buddy_alloc_sim.sc) — 64 页帧位图与异或伙伴物理内存分配器
- **内核数据结构建模**：以 `0x8010_0000 .. 0x8014_0000`（`64 × 4 KiB = 256 KiB`）作为受管物理页帧竞技场，维护单字 `u64 alloc_bitmap`、Order `0`（`4 KiB`）至 Order `6`（`256 KiB`）共 7 级双向空闲链表以及 `struct FrameMeta` 元数据数组（记录块状态、阶数、子系统归属标签 `SV39PTBL`/`KRNLSTCK`/`VRTIODMA`/`USER_COW` 与写时复制引用计数 `refcount`）。
- **自检闭环**：历经混合阶分配分裂、写时复制 `buddy_share_cow` 引用递增与延迟释放、Order-5 大页分配与优雅 OOM 拦截、乱序释放触发 `pfn ^ (1 << order)` 自底向上递归合并（验证 `splits == merges` 且无孤儿碎片）、以及整块 Order-6 满载分配与金丝雀签名（Canary Word）擦除校验五大阶段，输出 `[PASS] SimOS App buddy_alloc_sim: Verified!`。

---

## 四、在 `simcore run`、`simcore tui` 与 `SimCore Studio` 中运行与透视

以下所有命令均可在项目根目录下直接运行（假设已执行 `cargo build --release -p simcore-cli`，Windows PowerShell 下可将 `./target/release/simcore` 替换为 `.\target\release\simcore.exe`）。

### 1. 使用 `simcore run` / `simcore cc` / `simcore asm` 高速执行与导出剖析图谱

```bash
# [A] 运行 SimOS v1.0 微内核，同时开启 4-Wide OoO 乱序微架构仿真与香山风格 DiffTest 逐指令锁步验证
./target/release/simcore run simos/kernel/simos_v1.S --pipeline ooo --difftest \
    --flamegraph target/simos_v1_flame.svg --kanata target/simos_v1.kanata

# [B] 运行分块矩阵乘法应用 (-O3)，一键生成 SVG 热点火焰图与 Berkeley 双对数 Roofline 屋脊图
./target/release/simcore run simos/apps/matrix_roofline.sc -O3 --pipeline ooo --difftest \
    --flamegraph target/matrix_flame.svg --roofline target/matrix_roofline.svg

# [C] 对比 SysC -O0（未优化基线）与 -O3（RVA23 Zba/Zbb/Zicond）在密码学哈希应用上的指令精简与加速比
./target/release/simcore run simos/apps/rva23_crypto_hash.sc -O0 --difftest
./target/release/simcore run simos/apps/rva23_crypto_hash.sc -O3 --pipeline ooo --difftest

# [D] 检视 rva23_crypto_hash.sc 在 -O3 下生成的 TAC 中间表示与 RVA23 汇编指令 (sh3add / czero.*)
./target/release/simcore cc simos/apps/rva23_crypto_hash.sc -O3 -o target/crypto_o3.elf --emit-ir --emit-asm

# [E] 运行 64 页帧物理内存伙伴分配器并导出 Perfetto 轨迹 JSON
./target/release/simcore run simos/apps/buddy_alloc_sim.sc -O3 --pipeline ooo --difftest \
    --perfetto target/buddy_alloc.json
```

在终端输出的 `[SimCore Run Summary]` 中，可直接观测到：
- **`SimOS v1.0`** 在 `M-Mode`、`S-Mode` 与 `U-Mode` 三级特权态各自的精确周期占比、SoftTLB/译码缓存命中率以及 `DiffTest [PASS]` 零偏差锁步证书；
- **三大 `SysC` 应用** 在 `5-Stage` 顺序流水线与 `4-Wide OoO (ROB=64, PRF=96, LSQ=16)` 乱序超标量引擎下的 IPC 加速比、物理寄存器重命名消除的 `WAR/WAW` 假相关次数与 `STLF` 存储到加载转发命中数。

### 2. 使用 `simcore tui`（openEuler 无头 SSH 终端座舱）交互调试与时间旅行

在无图形界面的 openEuler 22.03 / 24.03 LTS 服务器或本地终端中，`simcore tui` 提供零依赖 ANSI 多窗格调试驾驶舱，支持直接加载 `.S` 内核或 `.sc` 应用源码：

```bash
# 1) 启动交互式终端多窗格座舱调试 SimOS v1.0 微内核
./target/release/simcore tui simos/kernel/simos_v1.S --harts 1

# 2) 使用 --cmds 非交互批处理脚本：全速运行 -> 一键时间旅行回退至上次 Trap -> 透视 Sv39 页表 -> 查看乱序流水线 -> 退出
./target/release/simcore tui simos/kernel/simos_v1.S --harts 1 --cmds "r 20000; trap; pt; ooo; q"

# 3) 在终端座舱中调试伙伴分配器，观察 0x8010_0000 物理页帧池的金丝雀签名变化
./target/release/simcore tui simos/apps/buddy_alloc_sim.sc --harts 1 --cmds "r 50000; mem 0x80100000 64; q"
```

#### `simcore tui` 常用观测命令速查表

| 终端指令 | 功能语义与 `SimOS` 推荐观测场景 |
| :--- | :--- |
| `s [N]` | 正向单步执行 `1` 或 `N` 个周期，逐条追踪 `_start` 降权、`satp` 开启或 `ecall` 入口 |
| `r [N]` / `c` | 连续高速推进（默认最多 `50,000` 周期，遇断点或 `SimSBI SRST` 自动停驻） |
| `b [N]` / `back [N]` | **4 KiB 稀疏脏页时光倒流**：精确倒退 `N` 步，无损回滚寄存器、CSR、Sv39 页表与物理内存 |
| `trap` | **一键回退至最近一次异常/中断前夕**：瞬间定位 `SimOS v1.0` 中 U 态触发系统调用或 `Sstc` 抢占的精确指令现场 |
| `pt` | **零副作用 Sv39 页表透视**：打印当前 Hart 的 `satp` 根页表及自动区间合并后的高半核、MMIO 与 `U=1` 映射表 |
| `ooo` | 渲染最近退休指令在 **4 发射乱序 `ROB=64 / PRF=96 / LSQ=16`** 各阶段（`F/D/Rn/DI/IS/EX/WB/CM`）的 ASCII 时序图 |
| `mem <addr> [len]` | 以十六进制+ASCII 双栏视图窥视任意物理内存（如 `mem 0x80100000 128` 检查伙伴分配器竞技场） |
| `bp <addr>` / `delbp` | 在指定虚拟或物理 PC 设置/清除硬件断点（如在 `s_trap_entry` 处拦截所有系统调用） |
| `reset` / `q` | 将系统与时光倒流日志完整复位至周期 `0`，或退出终端座舱 |

### 3. 使用 `SimCore Studio` 浏览器可视化驾驶舱全栈联调

启动离线自包含（零外部 CDN 依赖）的浏览器全栈工作台：

```bash
./target/release/simcore serve --addr 127.0.0.1:8080
```

在浏览器访问 `http://127.0.0.1:8080` 后，可通过以下动线对 `SimOS v1.0` 与三大 `SysC` 应用进行全景式白盒剖析：

1. **汇编加载与 `Sv39` + `Time-Travel` 内核联调（`SimOS v1.0`）**：
   - 在源码工作区切换至汇编模式并粘贴 [`kernel/simos_v1.S`](kernel/simos_v1.S)（或通过 `POST /api/assemble` 接口一键注入），点击 **连续运行 (`▸▸`)** 即可在底部 **UART0 终端** 看到启动时间戳、U 态四大系统调用回显与 `[PASS] SimOS v1.0` 横幅。
   - 打开 **Sv39 页表透视窗格**，直观检视 `0x0010_1000`（RTC）、`0x1000_0000`（UART0）、`0x4000_0000..0x4000_3000`（`U=1` 隔离任务段）以及 `0xFFFF_FFC0_8000_0000`（高半核别名）的权限位（`R/W/X/U/G/A/D`）分布。
   - 点击顶部 **`⏪ 回退至上次Trap`** 按钮，工作台利用 4 KiB 脏页增量检查点瞬间回退至 `U-Mode -> S-Mode` 陷入发生前的最后一拍，配合寄存器/CSR 面板观察 `scause`、`sepc`、`sstatus.SPP` 与 `stimecmp` 的精确硬件状态跳变。
2. **`SysC -O0..-O3` 编译透视与 `FlameGraph + Roofline` 同屏瓶颈归因**：
   - 将 [`apps/matrix_roofline.sc`](apps/matrix_roofline.sc)、[`apps/rva23_crypto_hash.sc`](apps/rva23_crypto_hash.sc) 或 [`apps/buddy_alloc_sim.sc`](apps/buddy_alloc_sim.sc) 载入 **SysC 编译器面板**，实时切换优化等级 `-O0` 与 `-O3 (RVA23)`，并排对比优化前后的 TAC IR 条数、生成的 `sh3add` / `czero.eqz` / `rev8` / `cpop` 指令序列与周期缩减比例。
   - 运行完成后切换至 **微架构与性能剖析面板**，同屏查看非侵入式影子调用栈生成的 **交互式 `SVG` 火焰图**（定位 `gemm_naive_ijk` vs `gemm_blocked_4x4` 或 `siphash24_mac` 的周期占比）以及 **Berkeley 双对数 `Roofline` 屋脊图**（观测算术强度相对 L1 / L2 / DRAM 三级带宽屋顶的位置演化），并可一键下载 `.svg`、Perfetto `.json` 与 Konata `Kanata v0004` 流水线轨迹文件用于实验报告撰写。

---

## 相关文档索引

- [`../README.md`](../README.md) — `SimCore` 项目主页、九大 Rust Crate 架构总览与快速上手指南
- [`../docs/design.md`](../docs/design.md) — `SimCore` 系统详细设计说明书（含 Sv39、Sstc、SoftTLB+超循环、4-Wide OoO 与 SysC `-O3` 规范）
- [`../docs/teaching-guide.md`](../docs/teaching-guide.md) — 十阶递进式实验教学指导手册（与 `SimOS v1.0` 形成“基础模块拆解 -> 综合微内核集成”教学闭环）
