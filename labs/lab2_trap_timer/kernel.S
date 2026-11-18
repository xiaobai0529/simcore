# ==============================================================================
# SimCore Teaching OS — Lab 2: M/S Trap Delegation & CLINT Timer Interrupts
# 复旦大学 SimCore 教学实验二：M/S/U 特权级切换、异常委托与 CLINT 时钟中断
# ==============================================================================
# 核心验证流程:
#   1. M 态设置 mtvec / stvec，配置 medeleg (委托 U 态 ecall) 与 mideleg (委托 SSIP/STIP)
#   2. 编程 CLINT mtimecmp (0x0200_4000)，通过 mret 降权进入 S 态
#   3. 连续响应 3 次 CLINT 时钟中断 (M 态更新 mtimecmp 并注入 SSIP 转发至 S 态处理)
#   4. 执行 S 态 -> M 态 ecall 陷入往返校验，以及 U 态 -> S 态委托 ecall 校验
# ==============================================================================

.equ UART0_BASE,       0x10000000
.equ UART_THR,         0x00
.equ UART_LSR,         0x05
.equ LSR_THR_EMPTY,    0x20

.equ CLINT_MTIMECMP,   0x02004000
.equ CLINT_MTIME,      0x0200BFF8
.equ TIMER_INTERVAL,   1200
.equ TARGET_TICKS,     3

.equ MSTATUS_MPP_MASK, 0x1800
.equ MSTATUS_MPP_S,    0x0800
.equ MSTATUS_MPIE,     0x0080
.equ MSTATUS_SIE,      0x0002
.equ SSTATUS_SPP,      0x0100
.equ SSTATUS_SPIE,     0x0020

.equ MIE_MTIE,         0x0080
.equ MIE_SSIE,         0x0002

.equ SBI_EXT_SRST,     0x53525354
.equ CUSTOM_M_CALL,    0x2026

.section .text
.globl _start

_start:
    # 1. 初始化 M 态与 S 态栈及 mscratch 现场区
    la      sp, s_stack_top
    la      t0, m_scratch_frame
    csrw    mscratch, t0

    # 2. 配置全物理地址空间 PMP 读写执行权限 (兼容严格 PMP 检查)
    li      t0, 0x3FFFFFFFFFFFFFFF
    csrw    pmpaddr0, t0
    li      t0, 0x0F
    csrw    pmpcfg0, t0

    # 3. 注册 M 态与 S 态异常向量表
    la      t0, m_trap_vector
    csrw    mtvec, t0
    la      t0, s_trap_vector
    csrw    stvec, t0

    # 4. 配置异常与中断委托:
    #    medeleg: Bit 8 (EnvCallFromU -> S-mode)
    #    mideleg: Bit 1 (SSIP) | Bit 5 (STIP) -> S-mode
    li      t0, (1 << 8)
    csrw    medeleg, t0
    li      t0, (1 << 1) | (1 << 5)
    csrw    mideleg, t0

    # 5. 编程 CLINT mtimecmp 启动首次时钟中断
    li      t0, CLINT_MTIME
    ld      t1, 0(t0)
    addi    t1, t1, TIMER_INTERVAL
    li      t0, CLINT_MTIMECMP
    sd      t1, 0(t0)

    # 6. 使能 M 态时钟中断 (MTIE) 与 S 态软件中断 (SSIE)
    li      t0, MIE_MTIE
    csrs    mie, t0
    li      t0, MIE_SSIE
    csrs    sie, t0

    la      a0, msg_boot
    call    uart_puts

    # 7. 配置 mstatus (MPP=Supervisor, MPIE=1, SIE=1) 并通过 mret 降权至 S 态
    csrr    t0, mstatus
    li      t1, MSTATUS_MPP_MASK
    not     t1, t1
    and     t0, t0, t1
    li      t1, (MSTATUS_MPP_S | MSTATUS_MPIE | MSTATUS_SIE)
    or      t0, t0, t1
    csrw    mstatus, t0

    la      t0, s_mode_main
    csrw    mepc, t0
    mret

# ==============================================================================
# S-Mode 主控逻辑: 等待 3 次时钟中断 + 验证 ecall 往返与 U 态异常委托
# ==============================================================================
s_mode_main:
    la      s0, s_tick_count
    li      s1, TARGET_TICKS
.Lwait_ticks:
    lw      t0, 0(s0)
    blt     t0, s1, .Lwait_ticks

    # 验证 S 态自定义 ecall 陷入 M 态 mtvec 并返回修改后的返回值 (40 + 2 = 42)
    li      a7, CUSTOM_M_CALL
    li      a0, 40
    ecall
    li      t0, 42
    bne     a0, t0, lab2_fail

    # 降权进入 U 态验证 medeleg (EnvCallFromU 直接委托至 S 态 s_trap_vector)
    li      t0, SSTATUS_SPP
    csrc    sstatus, t0
    li      t0, SSTATUS_SPIE
    csrs    sstatus, t0
    la      t0, u_mode_entry
    csrw    sepc, t0
    sret

u_mode_entry:
    # 运行于 U 态 (User Mode): 发起系统调用触发 EnvCallFromU (scause = 8)
    li      a7, 1
    li      a0, 0xCAFE
    ecall
1:
    j       1b

# ==============================================================================
# M-Mode 异常与 CLINT 时钟中断处理入口 (mtvec, 4B 对齐)
# ==============================================================================
    .balign 4
m_trap_vector:
    csrrw   t0, mscratch, t0
    sd      t1, 0(t0)
    sd      t2, 8(t0)
    sd      t3, 16(t0)

    csrr    t1, mcause
    bltz    t1, .Lm_handle_irq

    # 同步异常: 检查是否为 S 态自定义 ecall (mcause == 9)
    li      t2, 9
    bne     t1, t2, .Lm_check_srst
    li      t2, CUSTOM_M_CALL
    bne     a7, t2, .Lm_check_srst

    # 处理 CUSTOM_M_CALL: a0 += 2, mepc += 4
    addi    a0, a0, 2
    la      t2, m_ecall_count
    lw      t3, 0(t2)
    addi    t3, t3, 1
    sw      t3, 0(t2)

    csrr    t2, mepc
    addi    t2, t2, 4
    csrw    mepc, t2
    j       .Lm_trap_exit

.Lm_check_srst:
    # 若未启用内置 SimSBI，捕获 SRST 关机请求并以 ebreak 干净退出
    li      t2, SBI_EXT_SRST
    bne     a7, t2, lab2_fail
    csrw    mtvec, zero
    li      a0, 0
    ebreak

.Lm_handle_irq:
    # Machine Timer Interrupt (mcause & 0xfff == 7)
    andi    t2, t1, 0xFF
    li      t3, 7
    bne     t2, t3, lab2_fail

    la      t2, m_tick_count
    lw      t3, 0(t2)
    addi    t3, t3, 1
    sw      t3, 0(t2)

    li      t1, TARGET_TICKS
    bge     t3, t1, .Lm_disarm_timer

    # 设定下一次 CLINT mtimecmp 比较阈值
    li      t1, CLINT_MTIME
    ld      t2, 0(t1)
    addi    t2, t2, TIMER_INTERVAL
    li      t1, CLINT_MTIMECMP
    sd      t2, 0(t1)
    j       .Lm_forward_ssip

.Lm_disarm_timer:
    # 完成 3 次时钟节拍后将 mtimecmp 设为最大值以关闭后续时钟中断
    li      t1, CLINT_MTIMECMP
    li      t2, -1
    sd      t2, 0(t1)

.Lm_forward_ssip:
    # 置位 mip.SSIP 将时钟事件通过 mideleg 转发给 S 态内核
    li      t1, MIE_SSIE
    csrs    mip, t1

.Lm_trap_exit:
    ld      t3, 16(t0)
    ld      t2, 8(t0)
    ld      t1, 0(t0)
    csrrw   t0, mscratch, t0
    mret

# ==============================================================================
# S-Mode 委托中断与 U 态系统调用处理入口 (stvec, 4B 对齐)
# ==============================================================================
    .balign 4
s_trap_vector:
    addi    sp, sp, -32
    sd      ra, 24(sp)
    sd      t0, 16(sp)
    sd      t1, 8(sp)
    sd      a0, 0(sp)

    csrr    t0, scause
    bltz    t0, .Ls_handle_irq

    # 检查 U 态委托系统调用 (scause == 8: EnvCallFromU)
    li      t1, 8
    bne     t0, t1, lab2_fail

    # 核验 3 次时钟中断与 M 态 ecall 计数均已完成
    la      t0, s_tick_count
    lw      t1, 0(t0)
    li      t0, TARGET_TICKS
    bne     t1, t0, lab2_fail

    la      t0, m_ecall_count
    lw      t1, 0(t0)
    li      t0, 1
    bne     t1, t0, lab2_fail

    la      a0, msg_pass
    call    uart_puts

    # 通过 SimSBI SRST 关机 (若无 SBI 则陷入 m_trap_vector 兜底停机)
    li      a7, SBI_EXT_SRST
    li      a6, 0
    li      a0, 0
    li      a1, 0
    ecall
1:
    wfi
    j       1b

.Ls_handle_irq:
    # 清除挂起的 SSIP 位并递增 S 态时钟节拍计数
    csrci   sip, MIE_SSIE
    la      t0, s_tick_count
    lw      t1, 0(t0)
    addi    t1, t1, 1
    sw      t1, 0(t0)

    la      a0, msg_tick
    call    uart_puts

    ld      a0, 0(sp)
    ld      t1, 8(sp)
    ld      t0, 16(sp)
    ld      ra, 24(sp)
    addi    sp, sp, 32
    sret

lab2_fail:
    la      a0, msg_fail
    call    uart_puts
    csrw    mtvec, zero
    li      a0, 1
    ebreak
1:
    wfi
    j       1b

# ------------------------------------------------------------------------------
# UART 辅助打印例程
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
    sd      s2, 0(sp)
    mv      s2, a0
1:
    lbu     a0, 0(s2)
    beqz    a0, 2f
    call    uart_putc
    addi    s2, s2, 1
    j       1b
2:
    ld      s2, 0(sp)
    ld      ra, 8(sp)
    addi    sp, sp, 16
    ret

.section .rodata
msg_boot:
    .asciz "[SimCore Lab2] Configuring mtvec/stvec, medeleg/mideleg & CLINT mtimecmp...\n"
msg_tick:
    .asciz "[SimCore Lab2] S-Mode handled delegated CLINT timer interrupt!\n"
msg_pass:
    .asciz "[PASS] Lab2: Timer IRQ x3 & Trap Delegation Verified!\n"
msg_fail:
    .asciz "[FAIL] Lab2: Unexpected trap cause or tick count mismatch!\n"

.section .bss
    .balign 8
m_tick_count:
    .word 0
s_tick_count:
    .word 0
m_ecall_count:
    .word 0

    .balign 16
m_scratch_frame:
    .space 64
s_stack_bottom:
    .space 4096
s_stack_top:
