# Lab 9: RVA23 位操作/条件选择扩展与 Sstc 零陷入定时器 (`lab9_rva23_sstc`)

## 一、实验目标

1. 验证现代 RISC-V **RVA22/RVA23** 核心性能扩展指令：
   - **`Zba`**：利用 `sh2add`、`sh3add`、`add.uw`、`slli.uw` 单指令完成数组变址与无符号字零扩展寻址；
   - **`Zbb`**：利用 `rev8` 将大端设备树魔数 `0xEDFE0DD0` 翻转为 `0xD00DFEED`，并测试 `orc.b`、`cpop`、`clz`、`andn`、`max`；
   - **`Zicond`**：利用 `czero.eqz` + `czero.nez` 实现无分支三元选择以规避流水线冲刷。
2. 启用 **Sstc**（Supervisor-mode Timer Interrupts）：在 M 态置位 `menvcfg.STCE`，随后在 S 态直接读写 `stimecmp (0x14D)` 完成 3 次硬件时钟中断响应，证明全程 **零 M 态 SBI 陷入**。

## 二、预期输出与通关条件

```text
[SimCore Lab9] Testing RVA23 (Zba/Zbb/Zicond) & Sstc S-mode direct timer...
[SimCore Lab9] Zba(sh2add/sh3add), Zbb(rev8/orc.b/cpop/clz) & Zicond verified.
[SimCore Lab9] Sstc S-Timer IRQ handled directly via stimecmp (0 M-traps)!
[SimCore Lab9] Sstc S-Timer IRQ handled directly via stimecmp (0 M-traps)!
[SimCore Lab9] Sstc S-Timer IRQ handled directly via stimecmp (0 M-traps)!
[PASS] Lab9: RVA23 Zba/Zbb/Zicond & Sstc Zero-Trap Timer Verified!
```
