# Lab 10: Sv39 按需调页与写时复制 (CoW) 缺页异常恢复 (`lab10_cow_demand_paging`)

## 一、实验目标

1. **按需调页（Demand Paging）**：将用户态堆区 `VA = 0x4000_2000` 初始叶页表项设为 `V = 0`；当 U 态进程首次读取该地址触发 `LoadPageFault (scause = 13)` 时，S 态内核动态分配并清零一帧 4 KiB 物理页，挂载 `R|W|U|A|D|V` 权限并执行 `sfence.vma`，在**不递增 `sepc`** 的前提下通过 `sret` 无感重执行原访存指令。
2. **写时复制（Copy-on-Write, CoW）**：利用 Sv39 PTE 的软件保留位 `RSW (Bit 8)` 标记只读共享页 `VA = 0x4000_3000`（`W = 0`）；验证 U 态读操作零开销直通命中，而写操作触发 `StorePageFault (scause = 15)` 后由内核分配私有物理帧、完整拷贝 4 KiB 父页数据并升级 `W = 1`，最终核验子进程写入生效且原始共享父物理页毫发无损。

## 二、预期输出与通关条件

```text
[SimCore Lab10] Initializing Sv39 Demand Paging (V=0) & Shared CoW (W=0) mappings...
[SimCore Lab10] Handled LoadPageFault(13): allocated 4KiB zero frame at 0x40002000.
[SimCore Lab10] Handled StorePageFault(15): CoW copied 4KiB private frame at 0x40003000.
[PASS] Lab10: Sv39 Demand Paging & Copy-on-Write Page Fault Recovery Verified!
```
