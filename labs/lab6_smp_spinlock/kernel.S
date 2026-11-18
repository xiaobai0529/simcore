# ==============================================================================
# SimCore Teaching OS — Lab 6: Dual-Core SMP Spinlock & RV64A Atomics
# 复旦大学 SimCore 教学实验六：双核 SMP 引导唤醒、RV64A 原子自旋锁与并发计数校验
# ==============================================================================
# 核心验证流程:
#   1. 主核 Hart 0 通过内置 SimSBI HSM (EID=0x48534D, FID=0 sbi_hart_start)
#      在物理入口 hart1_entry 唤醒从核 Hart 1 并发执行!
#   2. 双核各自竞争同一把 amoswap.w.aq / amoswap.w.rl 互斥自旋锁各迭代 100 次，
#      同时执行 amoadd.d.aqrl 无锁原子累加 100 次!
#   3. 严格检验双核并发累加结果精确等于 200 (零丢失更新)!
# ==============================================================================

.equ UART0_BASE,       0x10000000
.equ UART_THR,         0x00
.equ UART_LSR,         0x05
.equ LSR_THR_EMPTY,    0x20

.equ SBI_EXT_HSM,      0x48534D
.equ SBI_HSM_START,    0
.equ SBI_HSM_STOP,     1
.equ SBI_EXT_SRST,     0x53525354

.equ ITER_PER_HART,    100
.equ EXPECTED_TOTAL,   200

.section .text
.globl _start

_start:
    # Hart 0 初始化专属主核栈
    la      sp, stack_hart0_top

    # 清零共享自旋锁、受锁保护计数器、原子计数器及从核完成标志
    la      t0, spinlock_word
    sw      zero, 0(t0)
    la      t0, locked_counter
    sd      zero, 0(t0)
    la      t0, atomic_counter
    sd      zero, 0(t0)
    la      t0, hart1_finished
    sw      zero, 0(t0)
    fence   rw, rw

    la      a0, msg_boot
    call    uart_puts

    # 调用 SimSBI HSM sbi_hart_start(hartid=1, start_addr=hart1_entry, opaque=0x2026)
    li      a7, SBI_EXT_HSM
    li      a6, SBI_HSM_START
    li      a0, 1
    la      a1, hart1_entry
    li      a2, 0x2026
    ecall
    bnez    a0, lab6_fail

    # Hart 0 与 Hart 1 并行执行 100 次临界区自旋锁累加
    call    contend_shared_counter

    # 等待从核 Hart 1 完成全部 100 次迭代
    la      t0, hart1_finished
.Lwait_hart1:
    lw      t1, 0(t0)
    beqz    t1, .Lwait_hart1
    fence   r, r

    # 校验自旋锁保护的读写计数器 == 200 且 amoadd.d 原子计数器 == 200
    la      t0, locked_counter
    ld      t1, 0(t0)
    li      t2, EXPECTED_TOTAL
    bne     t1, t2, lab6_fail

    la      t0, atomic_counter
    ld      t1, 0(t0)
    bne     t1, t2, lab6_fail

    la      a0, msg_pass
    call    uart_puts

    li      a7, SBI_EXT_SRST
    li      a6, 0
    li      a0, 0
    li      a1, 0
    ecall
    li      a0, 0
    ebreak

# ==============================================================================
# 从核 Hart 1 启动入口 (由 SimSBI HSM 唤醒: a0 = hartid = 1, a1 = opaque = 0x2026)
# ==============================================================================
hart1_entry:
    la      sp, stack_hart1_top

    # 校验 SimSBI HSM 传递的 opaque 参数
    li      t0, 0x2026
    bne     a1, t0, lab6_fail

    call    contend_shared_counter

    # 释放式写入完成标志通知主核 Hart 0，并调用 sbi_hart_stop 挂起从核
    la      t0, hart1_finished
    li      t1, 1
    amoswap.w.rl zero, t1, (t0)

    li      a7, SBI_EXT_HSM
    li      a6, SBI_HSM_STOP
    ecall
1:
    wfi
    j       1b

# ==============================================================================
# contend_shared_counter: 双核并发执行 100 次自旋锁临界区更新 + amoadd.d 更新
# ==============================================================================
contend_shared_counter:
    la      t0, spinlock_word
    la      t1, locked_counter
    la      t2, atomic_counter
    li      t3, ITER_PER_HART
    li      t4, 1

.Lcontend_loop:
    # --- Acquire Spinlock (amoswap.w.aq) ---
1:
    amoswap.w.aq t5, t4, (t0)
    bnez    t5, 1b

    # --- Critical Section: 非原子读-改-写受自旋锁严格互斥保护 ---
    ld      t6, 0(t1)
    addi    t6, t6, 1
    sd      t6, 0(t1)

    # --- Release Spinlock (amoswap.w.rl) ---
    amoswap.w.rl zero, zero, (t0)

    # --- Lock-Free RV64A Atomic Fetch-and-Add ---
    amoadd.d.aqrl zero, t4, (t2)

    addi    t3, t3, -1
    bnez    t3, .Lcontend_loop
    ret

lab6_fail:
    la      a0, msg_fail
    call    uart_puts
    li      a7, SBI_EXT_SRST
    li      a6, 0
    li      a0, 1
    li      a1, 1
    ecall
    li      a0, 1
    ebreak

# ------------------------------------------------------------------------------
# UART 辅助打印函数 (仅由主核 Hart 0 在串行阶段调用)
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
    sd      s0, 0(sp)
    mv      s0, a0
1:
    lbu     a0, 0(s0)
    beqz    a0, 2f
    call    uart_putc
    addi    s0, s0, 1
    j       1b
2:
    ld      s0, 0(sp)
    ld      ra, 8(sp)
    addi    sp, sp, 16
    ret

.section .rodata
msg_boot:
    .asciz "[SimCore Lab6] Hart 0 waking Hart 1 via SimSBI HSM (sbi_hart_start)...\n"
msg_pass:
    .asciz "[PASS] Lab6: SMP Dual-Hart Atomic Spinlock Counter = 200 Verified!\n"
msg_fail:
    .asciz "[FAIL] Lab6: SMP hart wakeup or atomic counter race detected!\n"

.section .bss
    # 独立缓存行对齐 (64B)，便于在 MESI 一致性剖析器中观察锁行与数据行状态跃迁
    .balign 64
spinlock_word:
    .word 0
    .balign 64
locked_counter:
    .quad 0
    .balign 64
atomic_counter:
    .quad 0
    .balign 64
hart1_finished:
    .word 0

    .balign 16
stack_hart0_bottom:
    .space 4096
stack_hart0_top:
stack_hart1_bottom:
    .space 4096
stack_hart1_top:
