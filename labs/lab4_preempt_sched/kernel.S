# ==============================================================================
# SimCore Teaching OS — Lab 4: SimOS Multitasking Microkernel & Syscalls
# 复旦大学 SimCore 教学实验四：SimOS 多任务进程控制块 (PCB) 调度器与系统调用
# ==============================================================================
# 核心架构:
#   - 3 个并发 U 态用户任务 (Task A / Task B / Task C)，各自拥有独立用户栈、内核栈与 PCB
#   - PCB 上下文帧保存被调用者保存寄存器 (ra, sp, s0..s11, sepc)
#   - S 态陷阱入口统一处理 U 态系统调用 (SYS_WRITE=64, SYS_YIELD=124, SYS_EXIT=93)
#     与 CLINT 抢占式时钟中断，通过 swtch 协程切换实现时间片轮转多任务交替执行!
# ==============================================================================

.equ UART0_BASE,       0x10000000
.equ UART_THR,         0x00
.equ UART_LSR,         0x05
.equ LSR_THR_EMPTY,    0x20

.equ CLINT_MTIMECMP,   0x02004000
.equ CLINT_MTIME,      0x0200BFF8
.equ PREEMPT_QUANTUM,  600

.equ MSTATUS_MPP_MASK, 0x1800
.equ MSTATUS_MPP_S,    0x0800
.equ MSTATUS_MPIE,     0x0080
.equ SSTATUS_SPP,      0x0100
.equ SSTATUS_SPIE,     0x0020

.equ MIE_MTIE,         0x0080
.equ MIE_SSIE,         0x0002

# Linux / RISC-V 标准系统调用号
.equ SYS_WRITE,        64
.equ SYS_EXIT,         93
.equ SYS_YIELD,        124
.equ SBI_EXT_SRST,     0x53525354

# 任务状态常量与 PCB 结构体偏移 (总大小 136 字节)
.equ TASK_READY,       1
.equ TASK_RUNNING,     2
.equ TASK_EXITED,      3

.equ PCB_STATE,        0
.equ PCB_PID,          8
.equ PCB_CTX,          16
# Context 内部偏移 (相对于 PCB_CTX):
#   0:ra, 8:sp, 16:s0, 24:s1, 32:s2, 40:s3, 48:s4, 56:s5,
#   64:s6, 72:s7, 80:s8, 88:s9, 96:s10, 104:s11, 112:sepc (共 120B)
.equ PCB_SIZE,         136
.equ NUM_TASKS,        3
.equ TRAPFRAME_SIZE,   272

.section .text
.globl _start

_start:
    la      sp, sched_stack_top
    la      t0, m_scratch_save
    csrw    mscratch, t0

    # 配置 PMP 全空间权限
    li      t0, 0x3FFFFFFFFFFFFFFF
    csrw    pmpaddr0, t0
    li      t0, 0x0F
    csrw    pmpcfg0, t0

    # 设置 M 态时钟转发向量与异常/中断委托 (U 态 ecall + S 态软件中断)
    la      t0, m_timer_relay_vec
    csrw    mtvec, t0
    li      t0, (1 << 8)
    csrw    medeleg, t0
    li      t0, (1 << 1) | (1 << 5)
    csrw    mideleg, t0

    # 启动 CLINT 抢占时钟
    li      t0, CLINT_MTIME
    ld      t1, 0(t0)
    addi    t1, t1, PREEMPT_QUANTUM
    li      t0, CLINT_MTIMECMP
    sd      t1, 0(t0)

    li      t0, MIE_MTIE
    csrs    mie, t0
    li      t0, MIE_SSIE
    csrs    sie, t0

    # 降权进入 S 态 SimOS 微内核初始化入口
    csrr    t0, mstatus
    li      t1, MSTATUS_MPP_MASK
    not     t1, t1
    and     t0, t0, t1
    li      t1, (MSTATUS_MPP_S | MSTATUS_MPIE)
    or      t0, t0, t1
    csrw    mstatus, t0

    la      t0, simos_kernel_init
    csrw    mepc, t0
    mret

# ==============================================================================
# SimOS S-Mode 微内核初始化与 Round-Robin 进程调度器
# ==============================================================================
simos_kernel_init:
    la      t0, s_trap_entry
    csrw    stvec, t0

    la      a0, msg_banner
    call    uart_puts

    # 初始化 Task 0 (Alpha) PCB
    la      t0, pcb_table
    li      t1, TASK_READY
    sd      t1, PCB_STATE(t0)
    sd      zero, PCB_PID(t0)
    la      t1, task_first_launch
    sd      t1, (PCB_CTX + 0)(t0)    # ctx.ra = task_first_launch
    la      t1, k_stack_0_top
    sd      t1, (PCB_CTX + 8)(t0)    # ctx.sp = k_stack_0_top
    la      t1, user_task_alpha
    sd      t1, (PCB_CTX + 16)(t0)   # ctx.s0 = initial sepc
    sd      t1, (PCB_CTX + 112)(t0)  # ctx.sepc
    la      t1, u_stack_0_top
    sd      t1, (PCB_CTX + 24)(t0)   # ctx.s1 = initial user sp

    # 初始化 Task 1 (Beta) PCB
    addi    t0, t0, PCB_SIZE
    li      t1, TASK_READY
    sd      t1, PCB_STATE(t0)
    li      t1, 1
    sd      t1, PCB_PID(t0)
    la      t1, task_first_launch
    sd      t1, (PCB_CTX + 0)(t0)
    la      t1, k_stack_1_top
    sd      t1, (PCB_CTX + 8)(t0)
    la      t1, user_task_beta
    sd      t1, (PCB_CTX + 16)(t0)
    sd      t1, (PCB_CTX + 112)(t0)
    la      t1, u_stack_1_top
    sd      t1, (PCB_CTX + 24)(t0)

    # 初始化 Task 2 (Gamma) PCB
    addi    t0, t0, PCB_SIZE
    li      t1, TASK_READY
    sd      t1, PCB_STATE(t0)
    li      t1, 2
    sd      t1, PCB_PID(t0)
    la      t1, task_first_launch
    sd      t1, (PCB_CTX + 0)(t0)
    la      t1, k_stack_2_top
    sd      t1, (PCB_CTX + 8)(t0)
    la      t1, user_task_gamma
    sd      t1, (PCB_CTX + 16)(t0)
    sd      t1, (PCB_CTX + 112)(t0)
    la      t1, u_stack_2_top
    sd      t1, (PCB_CTX + 24)(t0)

# ------------------------------------------------------------------------------
# Round-Robin 调度主循环
# ------------------------------------------------------------------------------
scheduler_loop:
    la      t0, exited_tasks
    lw      t1, 0(t0)
    li      t2, NUM_TASKS
    bge     t1, t2, .Lall_tasks_done

    li      s0, 0                    # pid = 0
    la      s1, pcb_table
.Lsched_scan:
    ld      t0, PCB_STATE(s1)
    li      t1, TASK_READY
    bne     t0, t1, .Lsched_next

    # 选中任务 s1，标记为 TASK_RUNNING 并切换内核栈上下文
    li      t1, TASK_RUNNING
    sd      t1, PCB_STATE(s1)
    la      t0, current_pcb
    sd      s1, 0(t0)

    la      a0, sched_ctx
    addi    a1, s1, PCB_CTX
    call    swtch

.Lsched_next:
    addi    s0, s0, 1
    addi    s1, s1, PCB_SIZE
    li      t0, NUM_TASKS
    blt     s0, t0, .Lsched_scan
    j       scheduler_loop

.Lall_tasks_done:
    # 检验总系统调用次数 >= 9 (3 个任务各执行 2 次 write + yield + 1 次 exit)
    la      t0, syscall_count
    lw      t1, 0(t0)
    li      t2, 9
    blt     t1, t2, lab4_fail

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
# swtch(old_ctx = a0, new_ctx = a1): 保存并切换 PCB 内核上下文 (ra, sp, s0..s11)
# ==============================================================================
swtch:
    sd      ra, 0(a0)
    sd      sp, 8(a0)
    sd      s0, 16(a0)
    sd      s1, 24(a0)
    sd      s2, 32(a0)
    sd      s3, 40(a0)
    sd      s4, 48(a0)
    sd      s5, 56(a0)
    sd      s6, 64(a0)
    sd      s7, 72(a0)
    sd      s8, 80(a0)
    sd      s9, 88(a0)
    sd      s10, 96(a0)
    sd      s11, 104(a0)

    ld      ra, 0(a1)
    ld      sp, 8(a1)
    ld      s0, 16(a1)
    ld      s1, 24(a1)
    ld      s2, 32(a1)
    ld      s3, 40(a1)
    ld      s4, 48(a1)
    ld      s5, 56(a1)
    ld      s6, 64(a1)
    ld      s7, 72(a1)
    ld      s8, 80(a1)
    ld      s9, 88(a1)
    ld      s10, 96(a1)
    ld      s11, 104(a1)
    ret

# ------------------------------------------------------------------------------
# task_first_launch: 新任务首次被调度时的 S->U 态跳板
# ------------------------------------------------------------------------------
task_first_launch:
    csrw    sscratch, sp             # sscratch 保存该任务的内核栈顶
    csrw    sepc, s0                 # s0 存放任务初始 U 态入口 PC
    li      t0, SSTATUS_SPP
    csrc    sstatus, t0              # SPP = 0 (返回 U 态)
    li      t0, SSTATUS_SPIE
    csrs    sstatus, t0              # SPIE = 1 (返回 U 态后开启中断)
    mv      sp, s1                   # 切换至任务独立 U 态栈
    sret

# ==============================================================================
# S-Mode 统一陷阱入口 (s_trap_entry): 处理 U 态系统调用与时钟抢占
# ==============================================================================
    .balign 4
s_trap_entry:
    csrrw   sp, sscratch, sp         # 交换用户 sp 与内核栈顶 sscratch
    addi    sp, sp, -TRAPFRAME_SIZE
    sd      ra, 0(sp)
    sd      gp, 16(sp)
    sd      tp, 24(sp)
    sd      t0, 32(sp)
    sd      t1, 40(sp)
    sd      t2, 48(sp)
    sd      s0, 56(sp)
    sd      s1, 64(sp)
    sd      a0, 72(sp)
    sd      a1, 80(sp)
    sd      a2, 88(sp)
    sd      a3, 96(sp)
    sd      a4, 104(sp)
    sd      a5, 112(sp)
    sd      a6, 120(sp)
    sd      a7, 128(sp)
    sd      s2, 136(sp)
    sd      s3, 144(sp)
    sd      s4, 152(sp)
    sd      s5, 160(sp)
    sd      s6, 168(sp)
    sd      s7, 176(sp)
    sd      s8, 184(sp)
    sd      s9, 192(sp)
    sd      s10, 200(sp)
    sd      s11, 208(sp)
    sd      t3, 216(sp)
    sd      t4, 224(sp)
    sd      t5, 232(sp)
    sd      t6, 240(sp)

    csrr    t0, sscratch             # 读取原用户态 sp
    sd      t0, 8(sp)
    csrr    t0, sepc
    sd      t0, 248(sp)
    csrr    t0, sstatus
    sd      t0, 256(sp)

    csrr    t0, scause
    bltz    t0, .Ls_preempt_irq

    # U 态系统调用 (scause == 8)
    li      t1, 8
    bne     t0, t1, lab4_fail

    # 系统调用返回地址 sepc += 4
    ld      t0, 248(sp)
    addi    t0, t0, 4
    sd      t0, 248(sp)

    la      t0, syscall_count
    lw      t1, 0(t0)
    addi    t1, t1, 1
    sw      t1, 0(t0)

    ld      t0, 128(sp)              # a7 = syscall_no
    li      t1, SYS_WRITE
    beq     t0, t1, .Lsys_write
    li      t1, SYS_YIELD
    beq     t0, t1, .Lsys_yield
    li      t1, SYS_EXIT
    beq     t0, t1, .Lsys_exit
    j       lab4_fail

.Lsys_write:
    # sys_write(fd=a0, buf=a1, len=a2) -> 打印字符串并返回写入字节数
    ld      a0, 80(sp)               # buf 指针
    call    uart_puts
    ld      t0, 88(sp)
    sd      t0, 72(sp)               # 返回值 a0 = len
    j       s_trap_restore

.Lsys_yield:
    la      t0, current_pcb
    ld      s0, 0(t0)
    ld      t1, 248(sp)
    sd      t1, (PCB_CTX + 112)(s0)  # 同步 PCB.sepc
    li      t1, TASK_READY
    sd      t1, PCB_STATE(s0)
    addi    a0, s0, PCB_CTX
    la      a1, sched_ctx
    call    swtch
    j       s_trap_restore

.Lsys_exit:
    la      t0, exited_tasks
    lw      t1, 0(t0)
    addi    t1, t1, 1
    sw      t1, 0(t0)

    la      t0, current_pcb
    ld      s0, 0(t0)
    li      t1, TASK_EXITED
    sd      t1, PCB_STATE(s0)
    addi    a0, s0, PCB_CTX
    la      a1, sched_ctx
    call    swtch
    j       s_trap_restore

.Ls_preempt_irq:
    # 抢占式时钟中断: 清除 SSIP 并触发当前运行任务让出 CPU
    csrci   sip, MIE_SSIE
    la      t0, current_pcb
    ld      s0, 0(t0)
    beqz    s0, s_trap_restore
    ld      t1, 248(sp)
    sd      t1, (PCB_CTX + 112)(s0)
    li      t1, TASK_READY
    sd      t1, PCB_STATE(s0)
    addi    a0, s0, PCB_CTX
    la      a1, sched_ctx
    call    swtch

s_trap_restore:
    ld      t0, 248(sp)
    csrw    sepc, t0
    li      t0, SSTATUS_SPP
    csrc    sstatus, t0
    li      t0, SSTATUS_SPIE
    csrs    sstatus, t0

    addi    t0, sp, TRAPFRAME_SIZE
    csrw    sscratch, t0             # 恢复内核栈顶至 sscratch

    ld      ra, 0(sp)
    ld      gp, 16(sp)
    ld      tp, 24(sp)
    ld      t0, 32(sp)
    ld      t1, 40(sp)
    ld      t2, 48(sp)
    ld      s0, 56(sp)
    ld      s1, 64(sp)
    ld      a0, 72(sp)
    ld      a1, 80(sp)
    ld      a2, 88(sp)
    ld      a3, 96(sp)
    ld      a4, 104(sp)
    ld      a5, 112(sp)
    ld      a6, 120(sp)
    ld      a7, 128(sp)
    ld      s2, 136(sp)
    ld      s3, 144(sp)
    ld      s4, 152(sp)
    ld      s5, 160(sp)
    ld      s6, 168(sp)
    ld      s7, 176(sp)
    ld      s8, 184(sp)
    ld      s9, 192(sp)
    ld      s10, 200(sp)
    ld      s11, 208(sp)
    ld      t3, 216(sp)
    ld      t4, 224(sp)
    ld      t5, 232(sp)
    ld      t6, 240(sp)
    ld      sp, 8(sp)                # 最后恢复用户态 sp
    sret

# ==============================================================================
# M-Mode CLINT 时钟中断转发器与关机兜底向量
# ==============================================================================
    .balign 4
m_timer_relay_vec:
    csrrw   t0, mscratch, t0
    sd      t1, 0(t0)
    sd      t2, 8(t0)
    csrr    t1, mcause
    bgez    t1, .Lm_srst_fallback

    # 重新设定下一时间片 mtimecmp 并置位 mip.SSIP 触发 S 态抢占
    li      t1, CLINT_MTIME
    ld      t2, 0(t1)
    addi    t2, t2, PREEMPT_QUANTUM
    li      t1, CLINT_MTIMECMP
    sd      t2, 0(t1)
    li      t1, MIE_SSIE
    csrs    mip, t1

    ld      t2, 8(t0)
    ld      t1, 0(t0)
    csrrw   t0, mscratch, t0
    mret

.Lm_srst_fallback:
    csrw    mtvec, zero
    li      a0, 0
    ebreak

lab4_fail:
    la      a0, msg_fail
    call    uart_puts
    csrw    mtvec, zero
    li      a0, 1
    ebreak

# ==============================================================================
# 3 个并发 U-Mode 用户态应用程序 (User Tasks A, B, C)
# ==============================================================================
user_task_alpha:
    li      a0, 1
    la      a1, msg_task_a1
    li      a2, 27
    li      a7, SYS_WRITE
    ecall

    li      a7, SYS_YIELD
    ecall

    li      a0, 1
    la      a1, msg_task_a2
    li      a2, 27
    li      a7, SYS_WRITE
    ecall

    li      a0, 0
    li      a7, SYS_EXIT
    ecall

user_task_beta:
    li      a0, 1
    la      a1, msg_task_b1
    li      a2, 26
    li      a7, SYS_WRITE
    ecall

    li      a7, SYS_YIELD
    ecall

    li      a0, 1
    la      a1, msg_task_b2
    li      a2, 26
    li      a7, SYS_WRITE
    ecall

    li      a0, 0
    li      a7, SYS_EXIT
    ecall

user_task_gamma:
    li      a0, 1
    la      a1, msg_task_c1
    li      a2, 27
    li      a7, SYS_WRITE
    ecall

    li      a7, SYS_YIELD
    ecall

    li      a0, 1
    la      a1, msg_task_c2
    li      a2, 27
    li      a7, SYS_WRITE
    ecall

    li      a0, 0
    li      a7, SYS_EXIT
    ecall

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
msg_banner:
    .asciz "[SimCore Lab4] SimOS Microkernel booting 3 concurrent U-mode tasks...\n"
msg_task_a1:
    .asciz "[Task Alpha] Slice 1/2 OK\n"
msg_task_a2:
    .asciz "[Task Alpha] Slice 2/2 OK\n"
msg_task_b1:
    .asciz "[Task Beta]  Slice 1/2 OK\n"
msg_task_b2:
    .asciz "[Task Beta]  Slice 2/2 OK\n"
msg_task_c1:
    .asciz "[Task Gamma] Slice 1/2 OK\n"
msg_task_c2:
    .asciz "[Task Gamma] Slice 2/2 OK\n"
msg_pass:
    .asciz "[PASS] Lab4: SimOS Multitasking Scheduler & Syscalls Verified!\n"
msg_fail:
    .asciz "[FAIL] Lab4: SimOS scheduler trap or syscall error!\n"

.section .bss
    .balign 8
current_pcb:
    .quad 0
exited_tasks:
    .word 0
syscall_count:
    .word 0

    .balign 16
sched_ctx:
    .space 128
pcb_table:
    .space (PCB_SIZE * NUM_TASKS)
m_scratch_save:
    .space 64

    .balign 16
sched_stack_bottom:
    .space 4096
sched_stack_top:
k_stack_0_bottom:
    .space 4096
k_stack_0_top:
k_stack_1_bottom:
    .space 4096
k_stack_1_top:
k_stack_2_bottom:
    .space 4096
k_stack_2_top:
u_stack_0_bottom:
    .space 4096
u_stack_0_top:
u_stack_1_bottom:
    .space 4096
u_stack_1_top:
u_stack_2_bottom:
    .space 4096
u_stack_2_top:
