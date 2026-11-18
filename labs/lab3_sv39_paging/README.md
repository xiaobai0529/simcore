# Lab 3: Sv39 三级页表构建与高半核虚拟内存激活 (`lab3_sv39_paging`)

## 一、实验目标

1. 在 `.bss` 段分配 4 KiB 页对齐的根页表（`pt_root`）、中间页目录（`pt_l1_*`）与叶页表（`pt_l0_*`）。
2. 同时建立三组三级页表映射：
   - **UART0 外设映射**：`0x0000_0000_1000_0000 -> 0x1000_0000`（`V|R|W|A|D`）
   - **内核过渡恒等映射**：`0x0000_0000_8000_0000 -> 0x8000_0000`（`V|R|W|X|A|D`）
   - **高半核虚拟地址别名**：`0xFFFF_FFC0_8000_0000 -> 0x8000_0000`（`VPN[2] = 258`）
3. 写入 `satp`（`MODE = 8`），执行 `sfence.vma` 刷新 TLB，将栈指针 `sp` 与程序计数器 `pc` 切换至 `0xFFFF_FFC0_8000_xxxx` 高半核空间运行并完成自检。

## 二、预期输出与通关条件

```text
[SimCore Lab3] Building 4KB Sv39 3-level page tables (root -> L1 -> L0)...
[SimCore Lab3] satp(MODE=8) active! Executing from High-VA 0xFFFFFFC08000xxxx.
[PASS] Lab3: Sv39 3-Level Page Table & High-VA Jump Verified!
```
