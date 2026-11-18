# Lab 2: M/S 特权级切换、异常委托与 CLINT 时钟中断 (`lab2_trap_timer`)

## 一、实验目标

1. 理解 RISC-V M/S/U 三级特权隔离机制，掌握通过 `mstatus.MPP` + `mepc` + `mret` 由机器态（M-mode）平滑进入监管态（S-mode），以及通过 `sstatus.SPP` + `sepc` + `sret` 进入用户态（U-mode）。
2. 编程核心本地中断器 **CLINT**（`mtime = 0x0200_BFF8`, `mtimecmp = 0x0200_4000`），捕获 3 次周期性硬件时钟中断并通过 `mip.SSIP` + `mideleg` 转发至 S 态处理。
3. 验证跨特权级同步异常往返（S 态 `ecall` 陷入 M 态并修改 `mepc += 4` 返回，以及 U 态 `ecall` 经 `medeleg` 直接委托至 S 态 `stvec`）。

## 二、预期输出与通关条件

```text
[SimCore Lab2] Configuring mtvec/stvec, medeleg/mideleg & CLINT mtimecmp...
[SimCore Lab2] S-Mode handled delegated CLINT timer interrupt!
[SimCore Lab2] S-Mode handled delegated CLINT timer interrupt!
[SimCore Lab2] S-Mode handled delegated CLINT timer interrupt!
[PASS] Lab2: Timer IRQ x3 & Trap Delegation Verified!
```
