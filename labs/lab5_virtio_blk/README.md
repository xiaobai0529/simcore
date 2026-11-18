# Lab 5: VirtIO-MMIO v2 块设备驱动与描述符链 DMA (`lab5_virtio_blk`)

## 一、实验目标

1. 探测 `0x1000_1000` 处的 VirtIO-MMIO v2 块设备（核验 `MagicValue = 0x74726976`、`Version = 2`、`DeviceID = 2`），完成标准状态机协商。
2. 构建三段式 Split Virtqueue 描述符链（`16B Header -> 512B Sector Data -> 1B Status`）：
   - 先通过 `VIRTIO_BLK_T_OUT (1)` 将 512 字节校验图样 DMA 写入第 0 扇区；
   - 再通过 `VIRTIO_BLK_T_IN (0)`（设置 `VIRTQ_DESC_F_WRITE`）将第 0 扇区读回独立内存缓冲区 `rx_sector_buf`；
   - 逐字节比对 512 字节内容与校验和。

## 二、预期输出与通关条件

```text
[SimCore Lab5] Probing VirtIO-MMIO v2 Block controller at 0x10001000...
[SimCore Lab5] Sector 0 DMA write (VIRTIO_BLK_T_OUT, 512B) completed.
[PASS] Lab5: VirtIO-MMIO Block Sector R/W Checksum Verified!
```
