# Lab 4: SimOS 多任务进程调度器与系统调用网关 (`lab4_preempt_sched`)

## 一、实验目标

1. 实现微型操作系统内核 **SimOS**，为 3 个并发用户态进程（`Alpha`、`Beta`、`Gamma`）分别分配独立的 4 KiB 用户栈、4 KiB 内核栈以及进程控制块（`PCB`）。
2. 利用 `csrrw sp, sscratch, sp` 实现 U/S 态安全换栈，完整保存 31 个通用寄存器与 `sepc`/`sstatus` 陷阱帧，并编写核心 `swtch(old_ctx, new_ctx)` 汇编协程完成内核栈与 `ra`/`sp`/`s0..s11` 切换。
3. 支持 `sys_write (64)`、`sys_yield (124)`、`sys_exit (93)` 系统调用及 CLINT 时钟抢占，验证多任务交替运行与退出回收。

## 二、预期输出与通关条件

```text
[SimCore Lab4] SimOS Microkernel booting 3 concurrent U-mode tasks...
[Task Alpha] Slice 1/2 OK
[Task Beta]  Slice 1/2 OK
[Task Gamma] Slice 1/2 OK
[Task Alpha] Slice 2/2 OK
[Task Beta]  Slice 2/2 OK
[Task Gamma] Slice 2/2 OK
[PASS] Lab4: SimOS Multitasking Scheduler & Syscalls Verified!
```
