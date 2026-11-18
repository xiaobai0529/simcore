# ==============================================================================
# SimCore Teaching OS — Lab 10: Sv39 Demand Paging & Copy-on-Write (CoW)
# 复旦大学 SimCore 教学实验十：Sv39 按需调页 (Demand Paging) 与写时复制 (CoW) 缺页恢复
# ==============================================================================
# 虚拟内存空间与缺页恢复实验设计:
#   - 内核恒等空间 (VPN[2]=2, U=0): 0x8000_0000 .. 0x8004_0000 (64 x 4KiB R/W/X)
#   - 外设 MMIO   (VPN[2]=0, U=0): 0x1000_0000 UART0 (4KiB R/W)
#   - 用户虚存空间 (VPN[2]=1, U=1):
#       * VA 0x4000_0000 (VPN[0]=0): U 态代码页 (R|X|U|A|V)
#       * VA 0x4000_1000 (VPN[0]=1): U 态用户栈 (R|W|U|A|D|V, sp = 0x4000_2000)
#       * VA 0x4000_2000 (VPN[0]=2): 惰性堆页 (初始 V=0 未映射 -> 触发 LoadPageFault 13)
#       * VA 0x4000_3000 (VPN[0]=3): 共享只读 CoW 页 (初始 R|U|A|V|RSW_COW, W=0 -> 写触发 StorePageFault 15)
# ==============================================================================

.equ UART0_BASE,       0x10000000
.equ UART_THR,         0x00
.equ UART_LSR,         0x05
.equ LSR_THR_EMPTY,    0x20

.equ DRAM_BASE,        0x80000000
.equ USER_CODE_VA,     0x40000000
.equ USER_STACK_TOP,   0x40002000
.equ LAZY_HEAP_VA,     0x40002000
.equ SHARED_COW_VA,    0x40003000

# Sv39 PTE 权限位与软件 RSW 写时复制标记位 (Bit 8 = 0x100)
.equ PTE_TABLE,        0x01
.equ PTE_MMIO_RW,      0xC7
.equ PTE_KERN_RWX,     0xCF
.equ PTE_USER_RX,      0x5B
.equ PTE_USER_RW,      0xDF
.equ PTE_USER_COW_RO,  0x153
.equ PTE_COW_BIT,      0x100

.equ MSTATUS_MPP_MASK, 0x1800
.equ MSTATUS_MPP_S,    0x0800
.equ SSTATUS_SPP,      0x0100
.equ SBI_EXT_SRST,     0x53525354
.equ SYS_EXIT,         93

.section .text
.globl _start

_start:
    la      sp, k_stack_top

    # 1. 配置全空间 NAPOT PMP 权限
    li      t0, -1
    csrw    pmpaddr0, t0
    li      t0, 0x1F
    csrw    pmpcfg0, t0

    la      t0, m_srst_fallback
    csrw    mtvec, t0

    # 2. 将 EnvCallFromU (8)、LoadPageFault (13)、StorePageFault (15) 委托至 S 态处理!
    li      t0, (1 << 8) | (1 << 13) | (1 << 15)
    csrw    medeleg, t0

    # 3. 降权进入 S 态虚存管理器初始化
    csrr    t0, mstatus
    li      t1, MSTATUS_MPP_MASK
    not     t1, t1
    and     t0, t0, t1
    li      t1, MSTATUS_MPP_S
    or      t0, t0, t1
    csrw    mstatus, t0

    la      t0, s_vm_init
    csrw    mepc, t0
    mret

# ==============================================================================
# S-Mode 虚拟内存初始化: 预填充共享父物理页 + 建立 Sv39 页表 + 进入 U 态
# ==============================================================================
s_vm_init:
    la      t0, s_vm_trap_handler
    csrw    stvec, t0
    la      t0, k_trap_stack_top
    csrw    sscratch, t0

    la      a0, msg_boot
    call    uart_puts

    # 1. 初始化共享父物理页 parent_cow_frame (首字写入父进程魔数，其余填充 0x55AA...)
    la      t0, parent_cow_frame
    li      t1, 0xCAFEBABE12345678
    sd      t1, 0(t0)
    li      t1, 0x55AA55AA55AA55AA
    addi    t2, t0, 8
    li      t3, 4096
    add     t3, t0, t3
1:
    sd      t1, 0(t2)
    addi    t2, t2, 8
    bltu    t2, t3, 1b

    # 2. 构建 MMIO 映射: pt_root[0] -> pt_l1_mmio[128] -> pt_l0_mmio[0] (UART0)
    la      s0, pt_root
    la      t0, pt_l1_mmio
    srli    t1, t0, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 0(s0)

    la      t2, pt_l0_mmio
    srli    t1, t2, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 1024(t0)

    li      t1, UART0_BASE
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_MMIO_RW
    sd      t1, 0(t2)

    # 3. 构建内核恒等映射: pt_root[2] -> pt_l1_kern[0] -> pt_l0_kern[0..63] (256 KiB, U=0)
    la      t0, pt_l1_kern
    srli    t1, t0, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 16(s0)               # pt_root[2]

    la      t2, pt_l0_kern
    srli    t1, t2, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 0(t0)

    li      t3, 0
    li      t4, 64
    li      t5, DRAM_BASE
    li      t6, 4096
.Lmap_kern_loop:
    srli    t1, t5, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_KERN_RWX
    sd      t1, 0(t2)
    addi    t2, t2, 8
    add     t5, t5, t6
    addi    t3, t3, 1
    blt     t3, t4, .Lmap_kern_loop

    # 4. 构建用户空间映射: pt_root[1] -> pt_l1_user[0] -> pt_l0_user[0..3] (VA 0x4000_0000..)
    la      t0, pt_l1_user
    srli    t1, t0, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 8(s0)                # pt_root[1] (VPN[2] = 1 -> VA 0x4000_0000)

    la      t2, pt_l0_user
    srli    t1, t2, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 0(t0)

    # pt_l0_user[0] (0x4000_0000): U 态代码页 (R|X|U|A|V)
    la      t1, user_code_page
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_USER_RX
    sd      t1, 0(t2)

    # pt_l0_user[1] (0x4000_1000): U 态栈页 (R|W|U|A|D|V)
    la      t1, u_stack_frame
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_USER_RW
    sd      t1, 8(t2)

    # pt_l0_user[2] (0x4000_2000): 惰性堆页保持未映射 (PTE = 0, V = 0)!
    sd      zero, 16(t2)

    # pt_l0_user[3] (0x4000_3000): 共享只读 CoW 页 (R|U|A|V|PTE_COW, W = 0)!
    la      t1, parent_cow_frame
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_USER_COW_RO
    sd      t1, 24(t2)

    # 5. 开启 Sv39 分页 (satp.MODE = 8) 并刷新 TLB
    srli    t0, s0, 12
    li      t1, (8 << 60)
    or      t0, t0, t1
    csrw    satp, t0
    sfence.vma zero, zero

    # 6. 切换至 U 态运行缺页与写时复制负载 (PC = 0x4000_0000, sp = 0x4000_2000)
    li      t0, SSTATUS_SPP
    csrc    sstatus, t0
    li      t0, USER_CODE_VA
    csrw    sepc, t0
    li      sp, USER_STACK_TOP
    sret

# ==============================================================================
# S-Mode 缺页异常与系统调用处理器 (处理 LoadPageFault=13, StorePageFault=15, Ecall=8)
# ==============================================================================
    .balign 4
s_vm_trap_handler:
    csrrw   sp, sscratch, sp
    addi    sp, sp, -80
    sd      ra, 0(sp)
    sd      t0, 8(sp)
    sd      t1, 16(sp)
    sd      t2, 24(sp)
    sd      t3, 32(sp)
    sd      t4, 40(sp)
    sd      a0, 48(sp)
    sd      a7, 56(sp)

    csrr    t0, scause
    li      t1, 13                   # Exception::LoadPageFault == 13
    beq     t0, t1, .Lhandle_demand_paging
    li      t1, 15                   # Exception::StorePageFault == 15
    beq     t0, t1, .Lhandle_cow_fault
    li      t1, 8                    # Exception::EnvCallFromU == 8
    beq     t0, t1, .Lhandle_user_exit
    j       lab10_fail

# ------------------------------------------------------------------------------
# 1. 按需调页恢复 (LoadPageFault, scause = 13, stval = 0x4000_2000)
# ------------------------------------------------------------------------------
.Lhandle_demand_paging:
    csrr    t0, stval
    li      t1, LAZY_HEAP_VA
    bne     t0, t1, lab10_fail

    # 清零新分配物理页帧 demand_phys_frame (4 KiB 匿名零页语义)
    la      t1, demand_phys_frame
    mv      t2, t1
    li      t3, 4096
    add     t3, t1, t3
1:
    sd      zero, 0(t2)
    addi    t2, t2, 8
    bltu    t2, t3, 1b

    # 更新叶页表项 pt_l0_user[2] = PA(demand_phys_frame) | R|W|U|A|D|V
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_USER_RW
    la      t2, pt_l0_user
    sd      t1, 16(t2)

    # 精确刷新故障虚址 TLB 项并递增按需调页计数 (不修改 sepc，直接重执行原访存指令!)
    sfence.vma t0, zero

    la      t1, demand_faults
    lw      t2, 0(t1)
    addi    t2, t2, 1
    sw      t2, 0(t1)

    la      a0, msg_demand_ok
    call    uart_puts
    j       .Ls_trap_return

# ------------------------------------------------------------------------------
# 2. 写时复制恢复 (StorePageFault, scause = 15, stval = 0x4000_3000)
# ------------------------------------------------------------------------------
.Lhandle_cow_fault:
    csrr    t0, stval
    li      t1, SHARED_COW_VA
    bne     t0, t1, lab10_fail

    # 读取 pt_l0_user[3] 并验证软件 PTE_COW 标记位存在
    la      t2, pt_l0_user
    ld      t1, 24(t2)
    andi    t3, t1, PTE_COW_BIT
    beqz    t3, lab10_fail

    # 提取原共享父物理页基址: parent_pa = ((pte >> 10) & 0xFFF_FFFF_FFFF) << 12
    srli    t1, t1, 10
    slli    t1, t1, 12               # t1 = parent_pa (恒等映射可直接读写!)

    # 分配私有物理页 child_cow_frame 并完整拷贝 4096 字节父页内容
    la      t3, child_cow_frame
    mv      t4, t3
    li      t0, 4096
    add     t0, t1, t0
1:
    ld      ra, 0(t1)
    sd      ra, 0(t4)
    addi    t1, t1, 8
    addi    t4, t4, 8
    bltu    t1, t0, 1b

    # 将 pt_l0_user[3] 重映射至私有页并升级为可写权限 (R|W|U|A|D|V, 清除 PTE_COW)
    srli    t3, t3, 12
    slli    t3, t3, 10
    ori     t3, t3, PTE_USER_RW
    sd      t3, 24(t2)

    csrr    t0, stval
    sfence.vma t0, zero

    la      t1, cow_faults
    lw      t2, 0(t1)
    addi    t2, t2, 1
    sw      t2, 0(t1)

    la      a0, msg_cow_ok
    call    uart_puts

.Ls_trap_return:
    ld      ra, 0(sp)
    ld      t0, 8(sp)
    ld      t1, 16(sp)
    ld      t2, 24(sp)
    ld      t3, 32(sp)
    ld      t4, 40(sp)
    ld      a0, 48(sp)
    ld      a7, 56(sp)
    addi    sp, sp, 80
    csrrw   sp, sscratch, sp
    sret

# ------------------------------------------------------------------------------
# 3. U 态测试完成退出校验 (EnvCallFromU, scause = 8)
# ------------------------------------------------------------------------------
.Lhandle_user_exit:
    ld      a0, 48(sp)
    bnez    a0, lab10_fail           # U 态返回值必须为 0

    la      t0, demand_faults
    lw      t1, 0(t0)
    li      t2, 1
    bne     t1, t2, lab10_fail

    la      t0, cow_faults
    lw      t1, 0(t0)
    bne     t1, t2, lab10_fail

    # 终极隔离性核验: 子进程私有页已被改写，而原始共享父物理页必须完好如初!
    la      t0, child_cow_frame
    ld      t1, 0(t0)
    li      t2, 0xDEADBEEF99990001
    bne     t1, t2, lab10_fail

    la      t0, parent_cow_frame
    ld      t1, 0(t0)
    li      t2, 0xCAFEBABE12345678
    bne     t1, t2, lab10_fail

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

lab10_fail:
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
m_srst_fallback:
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

# ==============================================================================
# 独立 4KiB 对齐的用户态测试代码页 (映射于 VA = 0x4000_0000, U = 1)
# ==============================================================================
    .balign 4096
user_code_page:
    # [U-Step 1] 首次读取未映射惰性堆页 0x4000_2000 -> 触发 LoadPageFault (13)
    li      s0, LAZY_HEAP_VA
    ld      t0, 0(s0)                # 缺页恢复后重执行，读出匿名零页初始值 0
    bnez    t0, .Lu_fail

    # 验证调页后的堆页可直接读写且不再触发二次缺页
    li      t1, 0xABCD12345678EF00
    sd      t1, 24(s0)
    ld      t2, 24(s0)
    bne     t1, t2, .Lu_fail

    # [U-Step 2] 先只读访问共享 CoW 页 0x4000_3000 -> 零异常直接命中父页数据!
    li      s1, SHARED_COW_VA
    ld      t0, 0(s1)
    li      t1, 0xCAFEBABE12345678
    bne     t0, t1, .Lu_fail

    # [U-Step 3] 向只读共享 CoW 页写入私有数据 -> 触发 StorePageFault (15) 写时复制分裂!
    li      t2, 0xDEADBEEF99990001
    sd      t2, 0(s1)

    # 验证新写入值生效，且同页相邻偏移处父页原有数据 (0x55AA...) 已被完整继承!
    ld      t3, 0(s1)
    bne     t2, t3, .Lu_fail
    ld      t4, 8(s1)
    li      t5, 0x55AA55AA55AA55AA
    bne     t4, t5, .Lu_fail

    # 全部成功: 调用 SYS_EXIT(0) 返回 S 态完成物理页隔离核验
    li      a0, 0
    li      a7, SYS_EXIT
    ecall

.Lu_fail:
    li      a0, 1
    li      a7, SYS_EXIT
    ecall
    .balign 4096

.section .rodata
msg_boot:
    .asciz "[SimCore Lab10] Initializing Sv39 Demand Paging (V=0) & Shared CoW (W=0) mappings...\n"
msg_demand_ok:
    .asciz "[SimCore Lab10] Handled LoadPageFault(13): allocated 4KiB zero frame at 0x40002000.\n"
msg_cow_ok:
    .asciz "[SimCore Lab10] Handled StorePageFault(15): CoW copied 4KiB private frame at 0x40003000.\n"
msg_pass:
    .asciz "[PASS] Lab10: Sv39 Demand Paging & Copy-on-Write Page Fault Recovery Verified!\n"
msg_fail:
    .asciz "[FAIL] Lab10: Page fault recovery or CoW physical isolation check failed!\n"

.section .bss
    .balign 8
demand_faults:
    .word 0
cow_faults:
    .word 0

    .balign 4096
pt_root:
    .space 4096
pt_l1_mmio:
    .space 4096
pt_l0_mmio:
    .space 4096
pt_l1_kern:
    .space 4096
pt_l0_kern:
    .space 4096
pt_l1_user:
    .space 4096
pt_l0_user:
    .space 4096

u_stack_frame:
    .space 4096
demand_phys_frame:
    .space 4096
parent_cow_frame:
    .space 4096
child_cow_frame:
    .space 4096

    .balign 16
k_stack_bottom:
    .space 4096
k_stack_top:
k_trap_stack_bottom:
    .space 4096
k_trap_stack_top:
