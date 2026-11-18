# ==============================================================================
# SimCore Teaching OS — Lab 7: Branch Prediction & Cache Locality Microbenchmark
# 复旦大学 SimCore 教学实验七：分支预测友好度与 L1-D 缓存空间局部性微架构剖析
# ==============================================================================
# 四阶段对比微基准负载 (供 simcore-pipeline 与 CacheProfiler 定量剖析):
#   Phase 1A: 高度可预测规律分支循环 (128 次迭代，Bimodal/GShare 命中率 >95%)
#   Phase 1B: 16 位 Galois LFSR 伪随机数据依赖分支 (展现分支预测失误流水线冲刷代价)
#   Phase 2A: 连续步长 (Stride = 8B) 顺序数组遍历 (充分利用 64B 缓存行空间局部性，高命中率)
#   Phase 2B: 跨行步长 (Stride = 64B) 跳跃数组遍历 (每次访存跨越整条缓存行，展现缺失惩罚)
# ==============================================================================

.equ UART0_BASE,       0x10000000
.equ UART_THR,         0x00
.equ UART_LSR,         0x05
.equ LSR_THR_EMPTY,    0x20
.equ SBI_EXT_SRST,     0x53525354

.equ BRANCH_ITERS,     128
.equ ARRAY_STRIDE_CNT, 256
# 256 * 64B = 16 KiB 工作集缓冲区
.equ ARENA_BYTES,      16384

.section .text
.globl _start

_start:
    la      sp, boot_stack_top

    la      a0, msg_start
    call    uart_puts

    # --------------------------------------------------------------------------
    # Phase 1A: 规律分支负载 (Predictable Monotonic Branch Loop)
    # --------------------------------------------------------------------------
    li      t0, 0                    # i = 0
    li      t1, BRANCH_ITERS         # limit = 128
    li      t2, 64                   # threshold = 64
    li      s0, 0                    # predictable accumulator
.Lpred_loop:
    blt     t0, t2, .Lpred_low       # 前 64 次恒跳转，后 64 次恒不跳转!
    addi    s0, s0, 3
    j       .Lpred_join
.Lpred_low:
    addi    s0, s0, 1
.Lpred_join:
    addi    t0, t0, 1
    blt     t0, t1, .Lpred_loop

    # 校验 Phase 1A: 64 * 1 + 64 * 3 = 256
    li      t3, 256
    bne     s0, t3, lab7_fail

    # --------------------------------------------------------------------------
    # Phase 1B: 伪随机分支负载 (16-bit Galois LFSR Unpredictable Branch Loop)
    # --------------------------------------------------------------------------
    li      t0, 0
    li      t1, BRANCH_ITERS
    li      t2, 0xACE1               # 非零 LFSR 种子
    li      t3, 0xB400               # 多项式掩码 x^16 + x^14 + x^13 + x^11 + 1
    li      s1, 0
.Llfsr_loop:
    andi    t4, t2, 1
    srli    t2, t2, 1
    beqz    t4, .Llfsr_zero          # 伪随机 0/1 分支，显著挑战低阶静态预测器!
    xor     t2, t2, t3
    addi    s1, s1, 5
    j       .Llfsr_next
.Llfsr_zero:
    addi    s1, s1, 2
.Llfsr_next:
    addi    t0, t0, 1
    blt     t0, t1, .Llfsr_loop

    beqz    s1, lab7_fail

    # --------------------------------------------------------------------------
    # 初始化 16 KiB 测试数组 (共 2048 个 64 位整数，arena[k] = k + 1)
    # --------------------------------------------------------------------------
    la      t0, cache_arena
    li      t1, 0
    li      t2, (ARENA_BYTES / 8)
.Linit_arena:
    addi    t3, t1, 1
    sd      t3, 0(t0)
    addi    t0, t0, 8
    addi    t1, t1, 1
    blt     t1, t2, .Linit_arena

    # --------------------------------------------------------------------------
    # Phase 2A: 高空间局部性顺序遍历 (Stride = 8 Bytes, 每 64B 缓存行命中 7/8 = 87.5%)
    # --------------------------------------------------------------------------
    la      t0, cache_arena
    li      t1, 0
    li      t2, ARRAY_STRIDE_CNT     # 连续读取前 256 个 8B 元素: sum(1..256) = 32896
    li      s2, 0
.Lseq_loop:
    ld      t3, 0(t0)
    add     s2, s2, t3
    addi    t0, t0, 8                # 步长 8 字节 (同一缓存行内连续 8 次访问!)
    addi    t1, t1, 1
    blt     t1, t2, .Lseq_loop

    li      t4, 32896
    bne     s2, t4, lab7_fail

    # --------------------------------------------------------------------------
    # Phase 2B: 跨缓存行颠簸遍历 (Stride = 64 Bytes, 每次访存跨越整条缓存行!)
    # --------------------------------------------------------------------------
    la      t0, cache_arena
    li      t1, 0
    li      t2, ARRAY_STRIDE_CNT     # 读取 arena[0, 8, 16, ..., 2040]
    li      s3, 0
.Lstride64_loop:
    ld      t3, 0(t0)
    add     s3, s3, t3
    addi    t0, t0, 64               # 步长 64 字节 (零空间局部性复用!)
    addi    t1, t1, 1
    blt     t1, t2, .Lstride64_loop

    # 校验 Phase 2B: sum_{k=0..255} (8*k + 1) = 8 * (255*256/2) + 256 = 261376
    li      t4, 261376
    bne     s3, t4, lab7_fail

    la      a0, msg_summary
    call    uart_puts
    la      a0, msg_pass
    call    uart_puts

    li      a7, SBI_EXT_SRST
    li      a6, 0
    li      a0, 0
    li      a1, 0
    ecall
    li      a0, 0
    ebreak

lab7_fail:
    la      a0, msg_fail
    call    uart_puts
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
    sd      s4, 0(sp)
    mv      s4, a0
1:
    lbu     a0, 0(s4)
    beqz    a0, 2f
    call    uart_putc
    addi    s4, s4, 1
    j       1b
2:
    ld      s4, 0(sp)
    ld      ra, 8(sp)
    addi    sp, sp, 16
    ret

.section .rodata
msg_start:
    .asciz "[SimCore Lab7] Running Predictable vs LFSR Branch & Stride-8B vs Stride-64B Cache workloads...\n"
msg_summary:
    .asciz "[SimCore Lab7] Checksums verified (seq=32896, stride64=261376).\n"
msg_pass:
    .asciz "[PASS] Lab7: Branch & Cache Locality Workload Completed!\n"
msg_fail:
    .asciz "[FAIL] Lab7: Workload checksum verification failed!\n"

.section .bss
    .balign 64
cache_arena:
    .space ARENA_BYTES

    .balign 16
boot_stack_bottom:
    .space 4096
boot_stack_top:
