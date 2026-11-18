# Lab 11: Sv48 四级页表虚存、Zbs 位图页框分配与 VirtIO-RNG 熵源 (`lab11_sv48_virtio_rng`)

## 一、实验目标

1. **Zbs 单比特物理页框分配器**：综合运用 RISC-V `B` 扩展中的 `Zbs` 单比特操作指令（`bset`、`bext`、`bclr`、`binvi`、`bexti`、`bclri`）与 `cpop`，实现单周期无掩码构造的物理页框位图（Page-Frame Bitmap）分配与回收。
2. **Sv48 四级页表虚拟内存（`SATP.MODE = 9`）**：构建 `L3 -> L2 -> L1 -> L0` 四级页表，映射 `UART0`（`0x1000_0000`）、`VirtIO-RNG`（`0x1000_2000`）、内核低地址恒等区（`0x8000_0000`）及 48 位规范高半核空间 `0xFFFF_8000_8000_0000`（`VPN[3] = 256`），激活 `satp` 后远跳转至高半核空间运行。
3. **VirtIO-RNG 硬件随机数发生器驱动**：在高半核虚存态探测 `0x1000_2000` 处的 VirtIO-RNG 设备（`DeviceID = 4`），从 `+0x100` 熵窗口采样连续 64 位真随机种子用于内核 KASLR 初始化。

## 二、运行与预期通关输出

运行 `simcore lab lab11_sv48_virtio_rng --difftest`，串口终端输出：

```text
[SimCore Lab11] Testing Zbs page-frame bitmap & building 4-level Sv48 page tables...
[SimCore Lab11] satp(MODE=9 Sv48) active at 0xFFFF80008000xxxx! VirtIO-RNG KASLR seed acquired.
[PASS] Lab11: Sv48 4-Level Paging, Zbs Bitmap & VirtIO-RNG Entropy Verified!
```
