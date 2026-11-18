# ==============================================================================
# SimCore Teaching OS — Lab 1: Bare-Metal Boot & NS16550A UART Driver
# 复旦大学 SimCore 教学实验一：RISC-V 裸机引导与 NS16550A 串口轮询驱动
# ==============================================================================
# 硬件内存映射 (QEMU virt 兼容):
#   - DRAM 起始物理基址 : 0x8000_0000
#   - UART0 MMIO 基址   : 0x1000_0000 (THR=+0, IER=+1, FCR=+2, LCR=+3, LSR=+5)
#   - SimSBI SRST 关机  : EID = 0x53525354 ("SRST"), FID = 0
# ==============================================================================

.equ UART0_BASE,      0x10000000
.equ UART_THR,        0x00
.equ UART_IER,        0x01
.equ UART_FCR,        0x02
.equ UART_LCR,        0x03
.equ UART_LSR,        0x05
.equ LSR_THR_EMPTY,   0x20
.equ SBI_EXT_SRST,    0x53525354

.section .text
.globl _start

_start:
    # 1. 初始化裸机内核栈指针 sp (16 字节对齐)
    la      sp, boot_stack_top

    # 2. 初始化 NS16550A UART0 控制器 (8N1 帧格式 + 启用 FIFO + 关闭串口中断)
    call    uart_init

    # 3. 输出启动横幅与系统信息
    la      a0, msg_boot
    call    uart_puts

    # 4. 输出自动评测通关标识 (Pass Banner)
    la      a0, msg_pass
    call    uart_puts

    # 5. 通过 SimSBI SRST 扩展优雅关机 (若未开启 SBI 则回退至 ebreak 停机)
    li      a7, SBI_EXT_SRST
    li      a6, 0
    li      a0, 0
    li      a1, 0
    ecall

    li      a0, 0
    ebreak
1:
    wfi
    j       1b

# ------------------------------------------------------------------------------
# uart_init: 配置 NS16550A 为 8 位数据位、无校验、1 位停止位 (8N1)
# ------------------------------------------------------------------------------
uart_init:
    li      t0, UART0_BASE
    sb      zero, UART_IER(t0)       # 禁用所有 UART 中断 (采用轮询模式)
    li      t1, 0x03                 # LCR = 0x03 (8 bits, no parity, 1 stop bit)
    sb      t1, UART_LCR(t0)
    li      t1, 0x07                 # FCR = 0x07 (启用并清空 RX/TX FIFO)
    sb      t1, UART_FCR(t0)
    ret

# ------------------------------------------------------------------------------
# uart_putc: 轮询 LSR.THRE 位并发送单字节字符 (a0 = char)
# ------------------------------------------------------------------------------
uart_putc:
    li      t0, UART0_BASE
1:
    lbu     t1, UART_LSR(t0)         # 读取线路状态寄存器 LSR
    andi    t1, t1, LSR_THR_EMPTY    # 检查 Bit 5 (THRE 发送保持寄存器空)
    beqz    t1, 1b                   # 若发送缓冲忙则继续自旋等待
    sb      a0, UART_THR(t0)         # 将字符写入 THR 触发串口发送
    ret

# ------------------------------------------------------------------------------
# uart_puts: 输出以 '\0' 结尾的 ASCII 字符串 (a0 = const char *str)
# ------------------------------------------------------------------------------
uart_puts:
    addi    sp, sp, -16
    sd      ra, 8(sp)
    sd      s0, 0(sp)
    mv      s0, a0
.Lputs_loop:
    lbu     a0, 0(s0)
    beqz    a0, .Lputs_done
    call    uart_putc
    addi    s0, s0, 1
    j       .Lputs_loop
.Lputs_done:
    ld      s0, 0(sp)
    ld      ra, 8(sp)
    addi    sp, sp, 16
    ret

.section .rodata
msg_boot:
    .asciz "[SimCore Lab1] Booting bare-metal RV64IMAC kernel at 0x80000000...\n[SimCore Lab1] NS16550A UART0 initialized at MMIO 0x10000000 (8N1, FIFO).\n"
msg_pass:
    .asciz "[PASS] Lab1: Hello UART16550A from SimCore!\n"

.section .bss
    .balign 16
boot_stack_bottom:
    .space 4096
boot_stack_top:
