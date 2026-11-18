# ==============================================================================
# SimCore Teaching OS — Lab 11: Sv48 4-Level Paging, Zbs Bitmap & VirtIO-RNG
# 复旦大学 SimCore 教学实验十一：Sv48 四级页表虚存、Zbs 单比特页框分配器与硬件熵源
# ==============================================================================
# 核心验证内容:
#   1. Zbs 单比特位操作扩展 (bset/bext/bclr/binv + *i 立即数变体):
#      实现 O(1) 物理页框位图分配器 (Page-Frame Bitmap Allocator)，分配 7 张四级页表页并检验释放回收。
#   2. Sv48 四级页表 (SATP.MODE = 9, 256 TiB 48-bit Canonical VA):
#      - 外设 MMIO 映射 : 0x0000_0000_1000_0000 (UART0) 与 0x0000_0000_1000_2000 (VirtIO-RNG)
#      - 内核恒等映射   : 0x0000_0000_8000_0000 -> PA 0x8000_0000 (64 x 4KiB)
#      - 48 位高半核别名: 0xFFFF_8000_8000_0000 -> PA 0x8000_0000 (VPN[3]=256, VPN[2]=2)
#   3. VirtIO-RNG 硬件随机数发生器 (0x1000_2000, DeviceID = 4):
#      在 Sv48 高半核虚存态探测硬件熵源并读取非零且不重复的 64 位 KASLR 随机种子!
# ==============================================================================

.equ UART0_BASE,          0x10000000
.equ UART_THR,            0x00
.equ UART_LSR,            0x05
.equ LSR_THR_EMPTY,       0x20

.equ VIRTIO1_RNG_BASE,    0x10002000
.equ VIRTIO_MAGIC,        0x74726976
.equ VIRTIO_DEV_RNG,      4
.equ VIRTIO_RNG_ENTROPY,  0x100

.equ DRAM_BASE,           0x80000000
.equ SV48_HIGH_DELTA,     0xFFFF800000000000

.equ PTE_TABLE,           0x01
.equ PTE_MMIO_RW,         0xC7
.equ PTE_KERNEL_RWX,      0xCF

.equ MSTATUS_MPP_MASK,    0x1800
.equ MSTATUS_MPP_S,       0x0800
.equ SBI_EXT_SRST,        0x53525354

.section .text
.globl _start

_start:
    la      sp, boot_stack_top

    # 1. 配置全空间 NAPOT PMP 权限并注册 M 态停机兜底向量
    li      t0, -1
    csrw    pmpaddr0, t0
    li      t0, 0x1F
    csrw    pmpcfg0, t0

    la      t0, m_halt_vector
    csrw    mtvec, t0

    # 2. 降权进入 S 态构建 Sv48 四级页表并测试 Zbs 与 VirtIO-RNG
    csrr    t0, mstatus
    li      t1, MSTATUS_MPP_MASK
    andn    t0, t0, t1
    li      t1, MSTATUS_MPP_S
    or      t0, t0, t1
    csrw    mstatus, t0

    la      t0, s_sv48_setup
    csrw    mepc, t0
    mret

# ==============================================================================
# S-Mode: Zbs 物理页框位图分配器自检 + Sv48 四级页表构建
# ==============================================================================
s_sv48_setup:
    la      a0, msg_boot
    call    uart_puts

    # --------------------------------------------------------------------------
    # [Step 1] 使用 Zbs 指令集实现 64 页物理页框位图分配与释放校验
    # --------------------------------------------------------------------------
    li      s1, 0                    # frame_bitmap = 0
    li      t0, 0
    li      t1, 7                    # 标记前 7 个页表物理帧 (Frames 0..6) 已分配
.Lzbs_alloc_pt:
    bset    s1, s1, t0               # frame_bitmap |= (1 << t0)
    bext    t2, s1, t0               # 提取刚置位的 bit，必须为 1
    beqz    t2, lab11_fail
    addi    t0, t0, 1
    blt     t0, t1, .Lzbs_alloc_pt

    # 检验已分配页框总数 cpop(s1) == 7
    cpop    t2, s1
    bne     t2, t1, lab11_fail

    # 动态分配临时页框 #42 -> 提取验证 -> binvi 翻转测试 -> bclr 释放回收!
    li      t0, 42
    bset    s1, s1, t0
    bexti   t2, s1, 42
    beqz    t2, lab11_fail

    binvi   s1, s1, 63               # 翻转 Bit 63 -> 1
    bexti   t2, s1, 63
    beqz    t2, lab11_fail
    bclri   s1, s1, 63               # 清除 Bit 63 -> 0

    bclr    s1, s1, t0               # 释放临时页框 #42
    bext    t2, s1, t0
    bnez    t2, lab11_fail
    cpop    t2, s1
    bne     t2, t1, lab11_fail       # 释放后活跃页表帧仍精确等于 7!

    # 保存最终页框位图供内核内省检查
    la      t0, frame_alloc_bitmap
    sd      s1, 0(t0)

    # --------------------------------------------------------------------------
    # [Step 2] 构建 Sv48 四级页表 (L3 Root -> L2 -> L1 -> L0 4KiB Leaves)
    # --------------------------------------------------------------------------
    la      s0, pt_l3_root

    # 2.1 低地址空间链: pt_l3_root[0] -> pt_l2_low
    la      t0, pt_l2_low
    srli    t1, t0, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 0(s0)                # VPN[3] = 0

    # 2.2 外设 MMIO 链: pt_l2_low[0] -> pt_l1_mmio[128] -> pt_l0_mmio[{0:UART0, 2:VirtIO-RNG}]
    la      t2, pt_l1_mmio
    srli    t1, t2, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 0(t0)                # VPN[2] = 0

    la      t3, pt_l0_mmio
    srli    t1, t3, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 1024(t2)             # VPN[1] = 128 (0x1000_xxxx)

    # pt_l0_mmio[0] -> UART0 (0x1000_0000)
    li      t1, UART0_BASE
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_MMIO_RW
    sd      t1, 0(t3)

    # pt_l0_mmio[2] -> VirtIO-RNG (0x1000_2000, VPN[0] = 2 -> 偏移 16B)
    li      t1, VIRTIO1_RNG_BASE
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_MMIO_RW
    sd      t1, 16(t3)

    # 2.3 内核恒等映射与 48 位高半核映射 (0xFFFF_8000_8000_0000: VPN[3]=256, VPN[2]=2)
    la      t2, pt_l2_high
    srli    t1, t2, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    li      t4, 256
    sh3add  t4, t4, s0               # &pt_l3_root[256] (利用 Zba sh3add 变址!)
    sd      t1, 0(t4)

    la      t3, pt_l1_dram
    srli    t1, t3, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 16(t0)               # pt_l2_low[2]  -> pt_l1_dram (恒等映射)
    sd      t1, 16(t2)               # pt_l2_high[2] -> pt_l1_dram (48-bit 高半核别名)

    la      t4, pt_l0_dram
    srli    t1, t4, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 0(t3)                # pt_l1_dram[0] -> pt_l0_dram

    # 填充 64 个 4KiB 物理页帧覆盖 256 KiB 内核镜像与栈空间
    li      t0, 0
    li      t1, 64
    li      t2, DRAM_BASE
    li      t5, 4096
.Lfill_sv48_l0:
    srli    t6, t2, 12
    slli    t6, t6, 10
    ori     t6, t6, PTE_KERNEL_RWX
    sd      t6, 0(t4)
    addi    t4, t4, 8
    add     t2, t2, t5
    addi    t0, t0, 1
    blt     t0, t1, .Lfill_sv48_l0

    # --------------------------------------------------------------------------
    # [Step 3] 写入 satp (MODE = 9 即 Sv48!)，刷新 TLB 并跃迁至 0xFFFF_8000_8000_xxxx
    # --------------------------------------------------------------------------
    srli    t0, s0, 12
    li      t1, (9 << 60)            # SATP_MODE_SV48 == 9
    or      t0, t0, t1
    csrw    satp, t0
    sfence.vma zero, zero

    li      t1, SV48_HIGH_DELTA
    add     sp, sp, t1
    la      t0, sv48_high_entry
    add     t0, t0, t1
    jr      t0

# ==============================================================================
# Sv48 High-Half Execution (运行于 48-bit Canonical VA = 0xFFFF_8000_8000_xxxx)
# ==============================================================================
sv48_high_entry:
    # 1. 验证当前真实取指 PC 高 32 位精确等于 0xFFFF_8000!
    auipc   t0, 0
    srli    t0, t0, 32
    li      t1, 0xFFFF8000
    bne     t0, t1, lab11_fail

    # 2. 通过四级页表映射的 MMIO 窗口探测 VirtIO-RNG (0x1000_2000, DeviceID == 4)
    li      s2, VIRTIO1_RNG_BASE
    lwu     t0, 0x000(s2)
    li      t1, VIRTIO_MAGIC
    bne     t0, t1, lab11_fail

    lwu     t0, 0x004(s2)
    li      t1, 2
    bne     t0, t1, lab11_fail

    lwu     t0, 0x008(s2)
    li      t1, VIRTIO_DEV_RNG
    bne     t0, t1, lab11_fail

    # 3. 连续读取两次 64 位硬件熵源 (+0x100) 生成 KASLR 随机种子，验证非零且不重复!
    ld      s3, VIRTIO_RNG_ENTROPY(s2)
    ld      s4, VIRTIO_RNG_ENTROPY(s2)
    beqz    s3, lab11_fail
    beqz    s4, lab11_fail
    beq     s3, s4, lab11_fail

    la      t0, kaslr_seed_slot
    sd      s3, 0(t0)

    la      a0, msg_sv48_ok
    call    uart_puts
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

lab11_fail:
    la      a0, msg_fail
    call    uart_puts
    li      a7, SBI_EXT_SRST
    li      a6, 0
    li      a0, 1
    li      a1, 1
    ecall
1:
    wfi
    j       1b

    .balign 4
m_halt_vector:
    csrw    mtvec, zero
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
msg_boot:
    .asciz "[SimCore Lab11] Testing Zbs page-frame bitmap & building 4-level Sv48 page tables...\n"
msg_sv48_ok:
    .asciz "[SimCore Lab11] satp(MODE=9 Sv48) active at 0xFFFF80008000xxxx! VirtIO-RNG KASLR seed acquired.\n"
msg_pass:
    .asciz "[PASS] Lab11: Sv48 4-Level Paging, Zbs Bitmap & VirtIO-RNG Entropy Verified!\n"
msg_fail:
    .asciz "[FAIL] Lab11: Sv48 translation, Zbs bitmap, or VirtIO-RNG check failed!\n"

.section .bss
    .balign 8
frame_alloc_bitmap:
    .quad 0
kaslr_seed_slot:
    .quad 0

    .balign 4096
pt_l3_root:
    .space 4096
pt_l2_low:
    .space 4096
pt_l2_high:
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
