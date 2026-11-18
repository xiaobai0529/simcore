# Lab 6: 双核 SMP 协同唤醒与 RV64A 原子自旋锁同步 (`lab6_smp_spinlock`)

## 一、实验目标

1. 在双核配置（`--harts 2`）下，由主核 Hart 0 调用内置 **SimSBI HSM** 扩展（`EID = 0x48534D`, `FID = 0`）唤醒从核 Hart 1 进入独立栈空间并发执行。
2. 基于 RV64A `amoswap.w.aq`（Acquire 语义）与 `amoswap.w.rl`（Release 语义）实现互斥自旋锁保护非原子临界区 `ld + addi + sd`，并同步对比 `amoadd.d.aqrl` 硬件原子加法，验证双核各迭代 100 次后结果精确等于 `200`。

## 二、预期输出与通关条件

```text
[SimCore Lab6] Hart 0 waking Hart 1 via SimSBI HSM (sbi_hart_start)...
[PASS] Lab6: SMP Dual-Hart Atomic Spinlock Counter = 200 Verified!
```
