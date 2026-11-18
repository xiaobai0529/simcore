# ==============================================================================
# SimCore Teaching OS — Lab 3: Sv39 3-Level Page Table & High-Half Kernel Jump
# 复旦大学 SimCore 教学实验三：Sv39 三级页表构建、satp 虚存激活与高半核虚址跳转
# ==============================================================================
# 虚拟地址空间规划 (Sv39 39-bit Canonical VA):
#   1. UART0 MMIO 恒等映射 : VA 0x0000_0000_1000_0000 -> PA 0x1000_0000 (4KB R/W)
#      VPN[2]=0,   VPN[1]=128, VPN[0]=0
#   2. 内核低地址恒等映射  : VA 0x0000_0000_8000_0000 -> PA 0x8000_0000 (64 x 4KB R/W/X)
#      VPN[2]=2,   VPN[1]=0,   VPN[0]=0..63
#   3. 高半核虚拟地址别名  : VA 0xFFFF_FFC0_8000_0000 -> PA 0x8000_0000 (64 x 4KB R/W/X)
#      VPN[2]=258, VPN[1]=0,   VPN[0]=0..63
# ==============================================================================

.equ UART0_BASE,       0x10000000
.equ UART_THR,         0x00
.equ UART_LSR,         0x05
.equ LSR_THR_EMPTY,    0x20

.equ DRAM_BASE,        0x80000000
.equ HIGH_VA_DELTA,    0xFFFFFFC000000000

# Sv39 PTE 标志位: V=0x01, R=0x02, W=0x04, X=0x08, U=0x10, G=0x20, A=0x40, D=0x80
.equ PTE_VALID_TABLE,  0x01
.equ PTE_MMIO_RW,      0xC7
.equ PTE_KERNEL_RWX,   0xCF

.equ MSTATUS_MPP_MASK, 0x1800
.equ MSTATUS_MPP_S,    0x0800
.equ SBI_EXT_SRST,     0x53525354

.section .text
.globl _start

_start:
    la      sp, boot_stack_top

    # 配置 PMP 全空间访问权限并注册 M 态停机兜底向量
    li      t0, 0x3FFFFFFFFFFFFFFF
    csrw    pmpaddr0, t0
    li      t0, 0x0F
    csrw    pmpcfg0, t0

    la      t0, m_halt_vector
    csrw    mtvec, t0

    # Sv39 地址转换在 S 态与 U 态生效: 先从 M 态降权至 S 态构建并启用页表
    csrr    t0, mstatus
    li      t1, MSTATUS_MPP_MASK
    not     t1, t1
    and     t0, t0, t1
    li      t1, MSTATUS_MPP_S
    or      t0, t0, t1
    csrw    mstatus, t0

    la      t0, s_paging_setup
    csrw    mepc, t0
    mret

# ==============================================================================
# S-Mode: 构建三级 4KB 页表 -> 写入 satp (MODE=8) -> sfence.vma -> 高地址跳转
# ==============================================================================
s_paging_setup:
    la      a0, msg_setup
    call    uart_puts

    # 1. 建立 MMIO 三级映射链: pt_root[0] -> pt_l1_mmio[128] -> pt_l0_mmio[0] (UART0)
    la      s0, pt_root
    la      t0, pt_l1_mmio
    srli    t1, t0, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_VALID_TABLE
    sd      t1, 0(s0)                # pt_root[0] -> pt_l1_mmio

    la      t2, pt_l0_mmio
    srli    t1, t2, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_VALID_TABLE
    sd      t1, 1024(t0)             # pt_l1_mmio[128] (128 * 8 = 1024) -> pt_l0_mmio

    li      t1, UART0_BASE
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_MMIO_RW
    sd      t1, 0(t2)                # pt_l0_mmio[0] -> PA 0x1000_0000 (4KB R/W/A/D)

    # 2. 建立内核 DRAM 三级映射链:
    #    pt_root[2]   (恒等 0x8000_0000)         -> pt_l1_dram
    #    pt_root[258] (高半核 0xFFFF_FFC0_8000_0000) -> pt_l1_dram
    la      t0, pt_l1_dram
    srli    t1, t0, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_VALID_TABLE
    sd      t1, 16(s0)               # pt_root[2] (2 * 8 = 16)

    li      t3, (258 * 8)            # VPN[2] = 258 -> 偏移 2064 字节
    add     t3, s0, t3
    sd      t1, 0(t3)                # pt_root[258] -> 共享同一 L1/L0 物理页表!

    la      t2, pt_l0_dram
    srli    t1, t2, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_VALID_TABLE
    sd      t1, 0(t0)                # pt_l1_dram[0] -> pt_l0_dram

    # 3. 循环填充 pt_l0_dram[0..63] 共 64 个 4KB 物理页 (覆盖 256 KiB 内核代码/数据/栈)
    li      t3, 0                    # page_idx = 0
    li      t4, 64                   # total_pages = 64
    li      t5, DRAM_BASE
    li      t6, 4096                 # page_size = 4096
.Lfill_l0_loop:
    srli    t1, t5, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_KERNEL_RWX
    sd      t1, 0(t2)
    addi    t2, t2, 8
    add     t5, t5, t6
    addi    t3, t3, 1
    blt     t3, t4, .Lfill_l0_loop

    # 4. 构造 satp = (8 << 60) | (pt_root_pa >> 12) 并刷新 TLB
    srli    t0, s0, 12
    li      t1, (8 << 60)
    or      t0, t0, t1
    csrw    satp, t0
    sfence.vma zero, zero

    # 5. 将 sp 与目标入口均重定向至高半核虚拟地址 0xFFFF_FFC0_8000_xxxx 并执行远跳转!
    li      t1, HIGH_VA_DELTA
    add     sp, sp, t1
    la      t0, high_va_entry
    add     t0, t0, t1
    jr      t0

# ==============================================================================
# High-Half Virtual Address Execution (运行于 VA = 0xFFFF_FFC0_8000_xxxx)
# ==============================================================================
high_va_entry:
    # 运行时自检: 读取当前真实 PC 高 32 位，必须严格等于 0xFFFF_FFC0!
    auipc   t0, 0
    srli    t0, t0, 32
    li      t1, 0xFFFFFFC0
    bne     t0, t1, lab3_fail

    # 通过高半核虚拟地址读取 .rodata 字符串并经由映射后的 UART0 输出通关横幅
    la      a0, msg_high_ok
    call    uart_puts

    la      a0, msg_pass
    call    uart_puts

    # 优雅关机
    li      a7, SBI_EXT_SRST
    li      a6, 0
    li      a0, 0
    li      a1, 0
    ecall
1:
    wfi
    j       1b

lab3_fail:
    la      a0, msg_fail
    call    uart_puts
    li      a7, SBI_EXT_SRST
    li      a6, 0
    li      a0, 1
    li      a1, 1
    ecall
1:
    j       1b

    .balign 4
m_halt_vector:
    # 若未启用 SimSBI，捕获 S 态 SRST ecall 并干净停机
    csrw    mtvec, zero
    ebreak

# ------------------------------------------------------------------------------
# UART 辅助打印函数 (兼容恒等地址与高半核虚址调用)
# ------------------------------------------------------------------------------
uart_putc:
    li      t2, UART0_BASE
1:
    lbu     t3, UART_LSR(t2)
    andi    t3, t3, LSR_THR_EMPTY
    beqz    t3, 1b
    sb      a0, UART_THR(t2)
    ret

uart_puts:
    addi    sp, sp, -16
    sd      ra, 8(sp)
    sd      s1, 0(sp)
    mv      s1, a0
1:
    lbu     a0, 0(s1)
    beqz    a0, 2f
    call    uart_putc
    addi    s1, s1, 1
    j       1b
2:
    ld      s1, 0(sp)
    ld      ra, 8(sp)
    addi    sp, sp, 16
    ret

.section .rodata
msg_setup:
    .asciz "[SimCore Lab3] Building 4KB Sv39 3-level page tables (root -> L1 -> L0)...\n"
msg_high_ok:
    .asciz "[SimCore Lab3] satp(MODE=8) active! Executing from High-VA 0xFFFFFFC08000xxxx.\n"
msg_pass:
    .asciz "[PASS] Lab3: Sv39 3-Level Page Table & High-VA Jump Verified!\n"
msg_fail:
    .asciz "[FAIL] Lab3: High-VA PC verification failed!\n"

.section .bss
    .balign 4096
pt_root:
    .space 4096
pt_l1_mmio:
    .space 4096
pt_l0_mmio:
    .space 4096
pt_l1_dram:
    .space 4096
pt_l0_dram:
    .space 4096

    .balign 16
boot_stack_bottom:
    .space 4096
boot_stack_top:
