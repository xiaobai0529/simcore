# 开发记录六：RVA23/B 扩展、Sv48 四级页表、SoftTLB 超循环加速与终端 TUI 收官

- **所属项目**：SimCore — 面向操作系统教学与全栈微架构剖析的 RISC-V 多核全系统模拟器
- **参赛队伍**：复旦大学 `SimCore`（`T2026102469913154`）
- **文档许可**：CC-BY-SA 4.0（详见根目录 `LICENSE-DOCS`）

---

## 1. RVA23 全扩展、Sv48 四级虚存与高阶实验扩展

为全面对标现代 RISC-V 应用级处理器演进方向，我们在指令集、编译器、MMU 与实验层完成了如下升级：

1. **完整 `B` 位操作扩展（`Zba + Zbb + Zbs` 共 40 条指令）+ `Zicond` + `Sstc`**：
   - 在 `simcore-isa`、`simcore-asm` 与 `simcore-core` 中完整支持地址生成（`sh1/2/3add`、`add.uw`、`slli.uw`）、基础位操作（`clz`/`ctz`/`cpop`/`rev8`/`orc.b`/`min`/`max` 等）、单比特位操作（`bset`/`bclr`/`binv`/`bext` 及其立即数形式）与无分支条件清零（`czero.eqz`/`czero.nez`）；
   - 实现 `Sstc` 监管态定时器比较寄存器 `stimecmp`（`0x14D`，受 `menvcfg.STCE` 控制），允许 S 态内核零 M 态陷入直接编程硬件时钟中断（`Lab 9`）。
2. **`SysC -O3` RVA23 代码生成与安全投机守卫**：
   - 在 `-O3` 下启用基本块局部公共子表达式消除（`CSE`）、`Zba` 变址寻址与 `Zicond` 条件选择无分支化。为防止无分支提前求值引发空指针访存或除零错误，优化器仅对不含访存、除法及调用副作用的纯算术分支实施 `If-Conversion`。在 `Lab 8` 上，`-O3` 相比 `-O0` 缩减了 `29.0%` 的 `.text` 机器码体积（`-27.9%` 汇编行数）与 `27.5%` 的运行周期。
3. **Sv39 写时复制（`Lab 10`）与 Sv48 四级页表 + `VirtIO-RNG`（`Lab 11`）**：
   - `Lab 10` 完整演示了 U 态懒分配缺页（`LoadPageFault = 13`）与 `fork()` 只读共享页写时复制（`StorePageFault = 15` 拷贝 4KB 物理帧升级可写权限并 `sret` 重执 `sd`）；
   - 在 `mmu.rs` 中新增 `SATP_MODE_SV48 = 9` 四级页表硬件遍历器（校验 `[63:48]` 第 47 位规范符号扩展，支持 `512GiB/1GiB/2MiB/4KiB` 叶子页），配合 `Lab 11` 验证高半核 `0xFFFF_8000_8000_0000` 跳转、`Zbs` 页帧位图管理与 `VirtIO-RNG`（`0x1000_2000`）硬件随机种子读取。

---

## 2. 耦合 `SoftTLB` + 宏指令融合超循环与 PMP 快照排障

### 2.1 性能优化：从逐拍三级遍历到 `159.30 / 167.49 MIPS` 超循环
最初开启 `DecodeCache` 时，虽然省去了位域解码，但每条取指与访存仍需走完整的三级页表 DRAM 遍历。我们在每核内引入了轻量级指令/数据快表（`uITLB` / 读写分离 `uDTLB`），仅在标准 `translate_vaddr` 已完成权限、`PMP` 物理保护校验并将 PTE 的 `A`/`D` 位落盘后才缓存该 4KB 页映射，同时在基本块构建期将 `lui+addi`、`auipc+addi`、`slli+add`、`addi+beqz/bnez` 融合为复合微操作 `FusedOp`。
- **实测效果**：在保持 `cycles`、`instret`、寄存器、内存及 L1/L2/TLB 剖析计数与未缓存黄金路径 100% 比特级一致的前提下，在 2 vCPU Linux 云主机（Intel Xeon Platinum 8259CL @ 2.50GHz）Release 构建下吞吐率达到 **Sv39 分页模式 `159.30 MIPS`（`22.51x` 加速）** 与 **裸机模式 `167.49 MIPS`（`18.75x` 加速）**；在 `openEuler 24.03 LTS` 容器内实测达 **Sv39 `124.88 MIPS`（`17.00x`）** 与 **裸机 `131.79 MIPS`（`14.34x`）**。

### 2.2 边界排障：硬件 PMP 锁定位在稀疏时间旅行恢复时的顺序问题
在联合测试 16 项硬件 `PmpUnit` 与时间旅行逆向回退时，我们发现：若客户机在运行中途设置了带锁定位（`L = 1`）的 `pmpcfg0`，随后用户执行逆向回退回到开机初态（此时快照稀疏 CSR 列表因 `pmpcfg0 == 0` 省略了该项），若 `restore_sparse_blob` 未先重置 `PmpUnit` 内部锁定位就直接回写 CSR，旧的 `L = 1` 锁定位会拒绝清零操作。我们在快照恢复入口显式重置 `PmpUnit` 并同步冲刷 `SoftTlb`，彻底消除了逆向回退后的权限残留。

---

## 3. 无头服务器终端调试台（`simcore tui`）与自动化质量门禁

针对无图形桌面的 openEuler 24.03 LTS 云主机实验场景，我们在 `crates/simcore-cli/src/tui.rs` 中构建了纯 ANSI 转义序列驱动的多窗格终端调试器 `simcore tui`，支持在普通 SSH 会话中查看寄存器/反汇编/页表/4发射乱序时间线并执行时间旅行倒退（`b` / `trap`）。配合 `Makefile`、`.gitlab-ci.yml` 与 `scripts/verify_contest_ready.py`，实现了编译零警告、全实验 `DiffTest` 零偏差、零外部依赖与文档链接/图表完整性的自动化守门。
