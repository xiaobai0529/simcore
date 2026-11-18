# ==============================================================================
# SimCore Teaching OS — Lab 9: RVA23 (Zba/Zbb/Zicond) & Sstc Zero-Trap Timer
# 复旦大学 SimCore 教学实验九：RVA23 位操作/条件选择扩展与 Sstc 零陷入时钟中断
# ==============================================================================
# 核心验证内容:
#   1. Zba 地址生成扩展 : sh2add, sh3add, add.uw, slli.uw 单周期变址寻址
#   2. Zbb 位操作扩展   : rev8 字节序翻转 (0xedfe0dd0 -> 0xd00dfeed)、orc.b、cpop、clz、andn、max
#   3. Zicond 条件清零  : czero.eqz + czero.nez + or 实现零分支三元选择 (cond ? A : B)
#   4. Sstc 监管态定时器 : M 态开启 menvcfg.STCE 与 mideleg.STIP，S 态直接读写 stimecmp (0x14D)
#                         触发并清除 3 次硬件 S-Timer 中断，全程 M 态陷入次数 == 0!
# ==============================================================================

.equ UART0_BASE,       0x10000000
.equ UART_THR,         0x00
.equ UART_LSR,         0x05
.equ LSR_THR_EMPTY,    0x20

.equ MSTATUS_MPP_MASK, 0x1800
.equ MSTATUS_MPP_S,    0x0800
.equ SSTATUS_SIE,      0x0002
.equ MIE_STIE,         0x0020

.equ SSTC_INTERVAL,    1200
.equ TARGET_TICKS,     3
.equ SBI_EXT_SRST,     0x53525354

.section .text
.globl _start

_start:
    la      sp, boot_stack_top

    # 1. 配置全空间 NAPOT PMP (pmpaddr0 = -1, pmpcfg0 = NAPOT|R|W|X = 0x1F)
    li      t0, -1
    csrw    pmpaddr0, t0
    li      t0, 0x1F
    csrw    pmpcfg0, t0

    # 2. 注册 M 态监控陷阱入口 (用于证明 Sstc 时钟中断全程零 M 态陷入!)
    la      t0, m_trap_monitor
    csrw    mtvec, t0

    # 3. 开启 mcounteren (CY|TM|IR = 0x7) 与 menvcfg.STCE (Bit 63)
    li      t0, 0x07
    csrw    mcounteren, t0
    li      t0, (1 << 63)
    csrs    menvcfg, t0

    # 4. 将 Supervisor Timer Interrupt (Bit 5) 委托至 S 态 stvec
    li      t0, MIE_STIE
    csrw    mideleg, t0

    # 5. 降权进入 S 态主测试入口
    csrr    t0, mstatus
    li      t1, MSTATUS_MPP_MASK
    andn    t0, t0, t1               # 使用 Zbb `andn` 清除 MPP 字段!
    li      t1, MSTATUS_MPP_S
    or      t0, t0, t1
    csrw    mstatus, t0

    la      t0, s_rva23_main
    csrw    mepc, t0
    mret

# ==============================================================================
# S-Mode: RVA23 指令集自检 + Sstc 硬件直通时钟中断测试
# ==============================================================================
s_rva23_main:
    la      a0, msg_boot
    call    uart_puts

    # --------------------------------------------------------------------------
    # [Step 1] Zba 地址生成扩展校验 (sh2add / sh3add / add.uw / slli.uw)
    # --------------------------------------------------------------------------
    la      s0, zba_lookup_table
    li      t0, 3
    sh3add  t1, t0, s0               # t1 = s0 + (3 << 3) = &zba_lookup_table[3]
    ld      t2, 0(t1)
    li      t3, 400
    bne     t2, t3, lab9_fail

    li      t0, 5
    li      t1, 100
    sh2add  t2, t0, t1               # t2 = 100 + (5 << 2) = 120
    li      t3, 120
    bne     t2, t3, lab9_fail

    li      t0, 0xFFFFFFFF00000009
    li      t1, 0x1000
    add.uw  t2, t0, t1               # zext32(t0) + 0x1000 = 0x1009
    li      t3, 0x1009
    bne     t2, t3, lab9_fail

    slli.uw t2, t0, 4                # zext32(9) << 4 = 0x90
    li      t3, 0x90
    bne     t2, t3, lab9_fail

    # --------------------------------------------------------------------------
    # [Step 2] Zbb 位操作扩展校验 (rev8 / orc.b / cpop / clz / max)
    # --------------------------------------------------------------------------
    # FDT 大端魔数 0xEDFE0DD0 -> 64 位 rev8 + 右移 32 位 -> 0xD00DFEED!
    li      t0, 0xEDFE0DD0
    rev8    t1, t0
    srli    t1, t1, 32
    li      t2, 0xD00DFEED
    bne     t1, t2, lab9_fail

    # orc.b 字节级并行非零检测
    li      t0, 0x0041000500008001
    orc.b   t1, t0
    li      t2, 0x00FF00FF0000FFFF
    bne     t1, t2, lab9_fail

    # cpop (汉明权重) 与 clz (前导零计数)
    li      t0, 0x00F00F05
    cpop    t1, t0
    li      t2, 10
    bne     t1, t2, lab9_fail

    clz     t1, t0
    li      t2, 40
    bne     t1, t2, lab9_fail

    li      t0, -50
    li      t1, 25
    max     t2, t0, t1
    bne     t2, t1, lab9_fail

    # --------------------------------------------------------------------------
    # [Step 3] Zicond 零分支三元条件选择 (cond ? 0xCAFE : 0xBEEF)
    # --------------------------------------------------------------------------
    li      s1, 0xCAFE
    li      s2, 0xBEEF

    # cond = 1 -> 期望选中 0xCAFE
    li      t0, 1
    czero.eqz t1, s1, t0
    czero.nez t2, s2, t0
    or      t3, t1, t2
    bne     t3, s1, lab9_fail

    # cond = 0 -> 期望选中 0xBEEF
    li      t0, 0
    czero.eqz t1, s1, t0
    czero.nez t2, s2, t0
    or      t3, t1, t2
    bne     t3, s2, lab9_fail

    la      a0, msg_isa_ok
    call    uart_puts

    # --------------------------------------------------------------------------
    # [Step 4] Sstc 零 M 态陷入定时器验证 (S 态直接编程 stimecmp 触发 3 次中断)
    # --------------------------------------------------------------------------
    la      t0, s_sstc_trap_vec
    csrw    stvec, t0

    rdtime  t0
    addi    t0, t0, SSTC_INTERVAL
    csrw    stimecmp, t0             # S 态直写 stimecmp (0x14D)，无需 SBI ecall!

    li      t0, MIE_STIE
    csrs    sie, t0
    csrsi   sstatus, SSTATUS_SIE

    la      s3, sstc_ticks
    li      s4, TARGET_TICKS
.Lwait_sstc:
    lw      t0, 0(s3)
    blt     t0, s4, .Lwait_sstc

    # 严格核验 M 态陷阱次数 == 0 (零 SBI 陷入开销!)
    la      t0, m_trap_count
    lw      t1, 0(t0)
    bnez    t1, lab9_fail

    la      a0, msg_pass
    call    uart_puts

    li      a7, SBI_EXT_SRST
    li      a6, 0
    li      a0, 0
    li      a1, 0
    ecall
1:
    wfi
    j       1b

# ==============================================================================
# S-Mode Sstc 时钟中断处理函数 (scause = (1 << 63) | 5)
# ==============================================================================
    .balign 4
s_sstc_trap_vec:
    addi    sp, sp, -32
    sd      ra, 24(sp)
    sd      t0, 16(sp)
    sd      t1, 8(sp)
    sd      a0, 0(sp)

    csrr    t0, scause
    bgez    t0, lab9_fail
    andi    t0, t0, 0xFF
    li      t1, 5                    # Interrupt::SupervisorTimer == 5
    bne     t0, t1, lab9_fail

    la      t0, sstc_ticks
    lw      t1, 0(t0)
    addi    t1, t1, 1
    sw      t1, 0(t0)

    li      t0, TARGET_TICKS
    bge     t1, t0, .Ldisarm_sstc

    # 直接更新 stimecmp 硬件自动撤销 STIP 挂起位!
    rdtime  t0
    addi    t0, t0, SSTC_INTERVAL
    csrw    stimecmp, t0
    j       .Lprint_sstc

.Ldisarm_sstc:
    li      t0, -1
    csrw    stimecmp, t0

.Lprint_sstc:
    la      a0, msg_tick
    call    uart_puts

    ld      a0, 0(sp)
    ld      t1, 8(sp)
    ld      t0, 16(sp)
    ld      ra, 24(sp)
    addi    sp, sp, 32
    sret

# ==============================================================================
# M-Mode 监控陷阱向量 (若 Sstc 期间误入 M 态则递增 m_trap_count 导致测试失败)
# ==============================================================================
    .balign 4
m_trap_monitor:
    li      t0, SBI_EXT_SRST
    beq     a7, t0, .Lm_clean_halt
    la      t0, m_trap_count
    lw      t1, 0(t0)
    addi    t1, t1, 1
    sw      t1, 0(t0)
.Lm_clean_halt:
    csrw    mtvec, zero
    ebreak

lab9_fail:
    la      a0, msg_fail
    call    uart_puts
    li      a7, SBI_EXT_SRST
    li      a6, 0
    li      a0, 1
    li      a1, 1
    ecall
    csrw    mtvec, zero
    li      a0, 1
    ebreak

# ------------------------------------------------------------------------------
# UART 辅助打印函数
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
    sd      s5, 0(sp)
    mv      s5, a0
1:
    lbu     a0, 0(s5)
    beqz    a0, 2f
    call    uart_putc
    addi    s5, s5, 1
    j       1b
2:
    ld      s5, 0(sp)
    ld      ra, 8(sp)
    addi    sp, sp, 16
    ret

.section .rodata
    .balign 8
zba_lookup_table:
    .quad 100, 200, 300, 400

msg_boot:
    .asciz "[SimCore Lab9] Testing RVA23 (Zba/Zbb/Zicond) & Sstc S-mode direct timer...\n"
msg_isa_ok:
    .asciz "[SimCore Lab9] Zba(sh2add/sh3add), Zbb(rev8/orc.b/cpop/clz) & Zicond verified.\n"
msg_tick:
    .asciz "[SimCore Lab9] Sstc S-Timer IRQ handled directly via stimecmp (0 M-traps)!\n"
msg_pass:
    .asciz "[PASS] Lab9: RVA23 Zba/Zbb/Zicond & Sstc Zero-Trap Timer Verified!\n"
msg_fail:
    .asciz "[FAIL] Lab9: RVA23 instruction result or Sstc timer verification failed!\n"

.section .bss
    .balign 8
sstc_ticks:
    .word 0
m_trap_count:
    .word 0

    .balign 16
boot_stack_bottom:
    .space 4096
boot_stack_top:
