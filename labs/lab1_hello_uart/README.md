# Lab 1: 裸机启动与 NS16550A 串口驱动 (`lab1_hello_uart`)

## 一、实验目标

1. 理解 RISC-V 处理器复位后的物理地址布局（DRAM 基址 `0x8000_0000`）。
2. 完成 C/汇编运行时所需的 16 字节对齐栈空间（`.bss` 段 4 KiB 栈）与 `sp` 初始化。
3. 通过内存映射 I/O（MMIO 基址 `0x1000_0000`）配置 NS16550A 串口控制器，轮询 `LSR`（Line Status Register，`+0x05`）的 `THRE` 位完成字符流输出，并通过 SimSBI `SRST` 扩展优雅关机。

## 二、关键硬件寄存器

| 寄存器偏移 | 名称 | 方向 | 功能说明 |
| :---: | :---: | :---: | :--- |
| `+0x00` | `THR` | W | 发送保持寄存器（写入单字节即发送至终端） |
| `+0x01` | `IER` | RW | 中断使能寄存器（轮询模式下置 `0`） |
| `+0x02` | `FCR` | W | FIFO 控制寄存器（写入 `0x07` 启用并清空收发队列） |
| `+0x03` | `LCR` | RW | 线路控制寄存器（写入 `0x03` 设为 8N1 帧格式） |
| `+0x05` | `LSR` | R | 线路状态寄存器（Bit 5 `0x20` 为 `1` 表示发送缓冲空闲） |

## 三、预期输出与通关条件

运行 `simcore run labs/lab1_hello_uart/kernel.S` 或 `simcore lab lab1_hello_uart --difftest`，终端应输出：

```text
[SimCore Lab1] Booting bare-metal RV64IMAC kernel at 0x80000000...
[SimCore Lab1] NS16550A UART0 initialized at MMIO 0x10000000 (8N1, FIFO).
[PASS] Lab1: Hello UART16550A from SimCore!
```
