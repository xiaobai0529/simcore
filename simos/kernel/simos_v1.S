# ==============================================================================
# SimOS v1.0 — Standalone Multi-Subsystem RISC-V 64-bit Teaching Mini-OS Kernel
# 复旦大学 SimCore 综合教学微内核：Sv39 虚存 + Sstc 定时器 + Goldfish RTC + U 态系统调用
# ==============================================================================
# 系统架构概览 (Multi-Subsystem Kernel Architecture):
#   1. M-Mode 固件引导层 (_start):
#      - 全物理地址空间 NAPOT PMP 授权 (pmpaddr0 = -1, pmpcfg0 = NAPOT|R|W|X = 0x1F)
#      - 开启 mcounteren (CY|TM|IR) 与 menvcfg.STCE (Bit 63) 硬件直通定时器扩展
#      - 配置异常/中断委托 (medeleg: U-ecall & PageFaults; mideleg: SSIP/STIP/SEIP)
#      - 通过 mret 平滑降权进入 S-Mode 微内核主入口 (s_kernel_entry)
#   2. Goldfish RTC 实时时钟驱动 (0x0010_1000):
#      - 遵循 TIME_LOW (0x00) 读锁存 TIME_HIGH (0x04) 硬件协议读取 64 位纳秒墙钟时间
#      - 输出启动横幅 "[SimOS v1.0] Booting on SimCore RV64..." 与启动时间戳遥测
#   3. Sv39 三级页表虚拟内存子系统 (MODE = 8, 4 KiB 粒度硬件地址转换):
#      - 外设 MMIO 映射 (VPN[2]=0, U=0): Goldfish RTC (0x0010_1000) + UART0 (0x1000_0000)
#      - 内核空间映射   (VPN[2]=2 & 258, U=0): 恒等 0x8000_0000 与高半核别名 0xFFFF_FFC0_8000_0000
#      - 用户任务隔离段 (VPN[2]=1, U=1):
#          * VA 0x4000_0000: U 态诊断代码与只读常量页 (R|X|U|A|V)
#          * VA 0x4000_1000: U 态数据与内核共享 vDSO 遥测页 (R|W|U|A|D|V)
#          * VA 0x4000_2000: U 态独立用户栈页 (R|W|U|A|D|V, 初始 sp = 0x4000_3000)
#   4. Sstc 零 M 态陷入时钟抢占与 U 态系统调用分发器 (s_trap_entry):
#      - S 态直写 stimecmp (CSR 0x14D) 触发并处理异步 S-Timer 抢占中断 (0 次 M 态陷入)
#      - 完整 272 字节 TrapFrame 上下文保护与 sstatus.SUM 跨态安全拷贝门控 (copy_from/to_user)
#      - 支持标准 Linux/RISC-V 系统调用:
#          * SYS_WRITE   (64)  : 受控验证用户缓冲区并通过 Sv39 UART0 输出字节流
#          * SYS_GETTIME (169) : 读取 Sv39 映射下的 Goldfish RTC 64 位纳秒时钟并写回用户空间
#          * SYS_GETPID  (172) : 从当前运行任务 PCB 读取进程标识符 (PID = 1)
#          * SYS_EXIT    (93)  : 回收任务状态、执行全子系统不变量校验并通过 SimSBI SRST 关机
# ==============================================================================

# ------------------------------------------------------------------------------
# 物理内存映射与外设寄存器偏移常量
# ------------------------------------------------------------------------------
.equ RTC_BASE,             0x00101000
.equ RTC_TIME_LOW,         0x00
.equ RTC_TIME_HIGH,        0x04

.equ UART0_BASE,           0x10000000
.equ UART_THR,             0x00
.equ UART_LSR,             0x05
.equ LSR_THR_EMPTY,        0x20

.equ VIRTIO0_BASE,         0x10001000
.equ DRAM_BASE,            0x80000000
.equ HIGH_VA_ALIAS,        0xFFFFFFC080000000

# U 态隔离任务虚拟地址布局 (VPN[2] = 1 -> 0x4000_0000 .. 0x4000_3000)
.equ USER_SEG_BASE,        0x40000000
.equ USER_CODE_VA,         0x40000000
.equ USER_DATA_VA,         0x40001000
.equ USER_STACK_BASE,      0x40002000
.equ USER_STACK_TOP,       0x40003000
.equ USER_SEG_END,         0x40003000

# Sv39 页表项权限标志位: V=0x01, R=0x02, W=0x04, X=0x08, U=0x10, G=0x20, A=0x40, D=0x80
.equ PTE_TABLE,            0x01
.equ PTE_MMIO_RW,          0xC7
.equ PTE_KERN_RWX,         0xEF
.equ PTE_USER_RX,          0x5B
.equ PTE_USER_RW,          0xD7

# 特权状态寄存器位掩码与 Sstc 定时器参数
.equ MSTATUS_MPP_MASK,     0x1800
.equ MSTATUS_MPP_S,        0x0800
.equ SSTATUS_SIE,          0x0002
.equ SSTATUS_SPIE,         0x0020
.equ SSTATUS_SPP,          0x0100
.equ SSTATUS_SUM,          0x40000
.equ MIE_STIE,             0x0020

.equ SSTC_QUANTUM,         320
.equ TARGET_SSTC_TICKS,    2

# Linux / RISC-V 64 标准系统调用号与 SimSBI 扩展号
.equ SYS_WRITE,            64
.equ SYS_EXIT,             93
.equ SYS_GETTIME,          169
.equ SYS_GETPID,           172
.equ SBI_EXT_SRST,         0x53525354

# 进程控制块 (PCB) 字段偏移与状态枚举
.equ TASK_READY,           1
.equ TASK_RUNNING,         2
.equ TASK_EXITED,          3
.equ INIT_TASK_PID,        1

.equ PCB_STATE,            0
.equ PCB_PID,              8
.equ PCB_ENTRY_VA,         16
.equ PCB_USER_SP,          24
.equ PCB_TICKS,            32
.equ PCB_SYSCALLS,         40
.equ PCB_EXIT_CODE,        48
.equ PCB_SIZE,             64

# S 态完整陷阱帧大小 (保存 x1..x31 + sepc + sstatus = 34 * 8 = 272 字节, 16B 对齐)
.equ TRAPFRAME_SIZE,       272

.section .text
.globl _start

# ==============================================================================
# 阶段一：M-Mode 硬件安全边界、Sstc 使能与异常/中断委托引导
# ==============================================================================
_start:
    # 若在多核 SMP 会话中启动，仅主核 Hart 0 执行引导，从核安全进入 WFI 低功耗休眠
    csrr    t0, mhartid
    bnez    t0, .Lsecondary_hart_park

    la      sp, k_boot_stack_top

    # 1. 配置 M-Mode 全物理地址空间 NAPOT PMP (pmpaddr0 = -1, pmpcfg0 = NAPOT|R|W|X = 0x1F)
    li      t0, -1
    csrw    pmpaddr0, t0
    li      t0, 0x1F
    csrw    pmpcfg0, t0

    # 2. 注册 M-Mode 监控与关机兜底向量 (同时用于验证 Sstc 全程零 M 态陷入)
    la      t0, m_trap_monitor
    csrw    mtvec, t0

    # 3. 开启硬件性能/时间计数器跨态读取权限与 Sstc (menvcfg.STCE = Bit 63)
    li      t0, 0x07
    csrw    mcounteren, t0
    li      t0, (1 << 63)
    csrs    menvcfg, t0

    # 4. 委托 U 态系统调用 (8) 与指令/加载/存储缺页异常 (12, 13, 15) 及 S 态中断 (1, 5, 9)
    li      t0, (1 << 8) | (1 << 12) | (1 << 13) | (1 << 15)
    csrw    medeleg, t0
    li      t0, (1 << 1) | (1 << 5) | (1 << 9)
    csrw    mideleg, t0

    # 5. 设置 mstatus.MPP = S-Mode (01)，使用 RVA23 Zbb `andn` 清除原 MPP 位并降权跳转
    csrr    t0, mstatus
    li      t1, MSTATUS_MPP_MASK
    andn    t0, t0, t1
    li      t1, MSTATUS_MPP_S
    or      t0, t0, t1
    csrw    mstatus, t0

    la      t0, s_kernel_entry
    csrw    mepc, t0
    mret

.Lsecondary_hart_park:
    wfi
    j       .Lsecondary_hart_park

# ==============================================================================
# 阶段二：S-Mode 内核启动、Goldfish RTC 读取、Sv39 建表激活与 U 态任务派发
# ==============================================================================
s_kernel_entry:
    # 允许 U 态读取 cycle/time/instret 只读计数器，并注册统一 S 态陷阱入口
    li      t0, 0x07
    csrw    scounteren, t0
    la      t0, s_trap_entry
    csrw    stvec, t0

    # 1. 打印 SimOS v1.0 启动横幅并读取 Goldfish RTC 初始 64 位纳秒时间
    la      a0, msg_boot_banner
    call    uart_puts

    call    rtc_read_ns
    beqz    a0, simos_fail           # 启动至此已消耗若干周期，RTC 纳秒读数必然非零
    la      t0, boot_rtc_ns
    sd      a0, 0(t0)
    mv      s2, a0

    la      a0, msg_rtc_boot
    call    uart_puts
    mv      a0, s2
    call    uart_put_hex64
    la      a0, msg_newline
    call    uart_puts

    # 2. 初始化 Sv39 三级页表并激活 satp (MODE = 8)
    call    sv39_mmu_init

    # 验证高半核虚拟地址别名 (0xFFFF_FFC0_8000_0000) 与恒等地址映射指向同一物理内核镜像
    li      t0, DRAM_BASE
    lw      t1, 0(t0)
    li      t2, HIGH_VA_ALIAS
    lw      t3, 0(t2)
    bne     t1, t3, simos_fail

    # 验证启用 Sv39 后 S 态仍可通过虚拟地址正常访问 UART0 与 Goldfish RTC
    call    rtc_read_ns
    bltu    a0, s2, simos_fail

    la      a0, msg_sv39_ok
    call    uart_puts

    # 3. 初始化 PID = 1 诊断进程 PCB 与内核/用户共享遥测页
    la      s0, pcb_init_task
    li      t0, TASK_RUNNING
    sd      t0, PCB_STATE(s0)
    li      t0, INIT_TASK_PID
    sd      t0, PCB_PID(s0)
    li      t0, USER_CODE_VA
    sd      t0, PCB_ENTRY_VA(s0)
    li      t0, USER_STACK_TOP
    sd      t0, PCB_USER_SP(s0)
    sd      zero, PCB_TICKS(s0)
    sd      zero, PCB_SYSCALLS(s0)
    li      t0, -1
    sd      t0, PCB_EXIT_CODE(s0)

    la      t0, current_pcb
    sd      s0, 0(t0)

    la      t0, user_data_frame
    sd      s2, 24(t0)               # 在共享页 +24 处发布内核 boot_rtc_ns 供 U 态交叉比对

    # 4. 编程 Sstc stimecmp 硬件定时器并进入隔离 U 态运行诊断进程
    la      t0, k_trap_stack_top
    csrw    sscratch, t0

    rdtime  t0
    addi    t0, t0, SSTC_QUANTUM
    csrw    stimecmp, t0             # S 态直写 CSR 0x14D 设定首次时钟节拍

    li      t0, MIE_STIE
    csrs    sie, t0

    # 配置 sstatus: SPP=0 (返回 U 态), SPIE=1 (进入 U 态后自动开启中断), SUM=0 (默认禁止直读用户页)
    li      t0, (SSTATUS_SPP | SSTATUS_SUM | SSTATUS_SIE)
    csrc    sstatus, t0
    li      t0, SSTATUS_SPIE
    csrs    sstatus, t0

    li      t0, USER_CODE_VA
    csrw    sepc, t0
    li      sp, USER_STACK_TOP
    sret

# ==============================================================================
# Sv39 三级页表构建子程序: 映射 Goldfish RTC + UART0 + 内核段 + U 态隔离任务段
# ==============================================================================
sv39_mmu_init:
    la      s0, pt_root

    # [A] 外设 MMIO 映射链 (VPN[2] = 0 -> pt_l1_mmio)
    la      t0, pt_l1_mmio
    srli    t1, t0, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 0(s0)                # pt_root[0] -> pt_l1_mmio

    # A.1 Goldfish RTC (0x0010_1000): VPN[2]=0, VPN[1]=0, VPN[0]=257 (偏移 257*8 = 2056)
    la      t2, pt_l0_rtc
    srli    t1, t2, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 0(t0)                # pt_l1_mmio[0] -> pt_l0_rtc

    li      t1, RTC_BASE
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_MMIO_RW
    li      t3, 257
    sh3add  t3, t3, t2               # Zba `sh3add`: &pt_l0_rtc[257] = t2 + 257 * 8
    sd      t1, 0(t3)

    # A.2 NS16550A UART0 (0x1000_0000) & VirtIO0 (0x1000_1000): VPN[2]=0, VPN[1]=128
    la      t2, pt_l0_uart
    srli    t1, t2, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 1024(t0)             # pt_l1_mmio[128] (128 * 8 = 1024) -> pt_l0_uart

    li      t1, UART0_BASE
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_MMIO_RW
    sd      t1, 0(t2)                # pt_l0_uart[0] -> UART0 (4 KiB R/W, U=0)

    li      t1, VIRTIO0_BASE
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_MMIO_RW
    sd      t1, 8(t2)                # pt_l0_uart[1] -> VIRTIO0 (4 KiB R/W, U=0)

    # [B] 内核代码/数据/页表/栈段 (VPN[2]=2 恒等映射 + VPN[2]=258 高半核别名, 64 x 4 KiB = 256 KiB)
    la      t0, pt_l1_kern
    srli    t1, t0, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 16(s0)               # pt_root[2] -> pt_l1_kern
    li      t3, 258
    sh3add  t3, t3, s0
    sd      t1, 0(t3)                # pt_root[258] -> 共享同一 pt_l1_kern

    la      t2, pt_l0_kern
    srli    t1, t2, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 0(t0)                # pt_l1_kern[0] -> pt_l0_kern

    li      t3, 0
    li      t4, 64
    li      t5, DRAM_BASE
    li      t6, 4096
.Lmap_kern_pages:
    srli    t1, t5, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_KERN_RWX
    sd      t1, 0(t2)
    addi    t2, t2, 8
    add     t5, t5, t6
    addi    t3, t3, 1
    blt     t3, t4, .Lmap_kern_pages

    # [C] U 态诊断任务隔离虚存段 (VPN[2]=1 -> VA 0x4000_0000 .. 0x4000_3000, U=1)
    la      t0, pt_l1_user
    srli    t1, t0, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 8(s0)                # pt_root[1] -> pt_l1_user

    la      t2, pt_l0_user
    srli    t1, t2, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_TABLE
    sd      t1, 0(t0)                # pt_l1_user[0] -> pt_l0_user

    la      t1, user_code_page
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_USER_RX
    sd      t1, 0(t2)                # VA 0x4000_0000 -> user_code_page (R|X|U|A|V)

    la      t1, user_data_frame
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_USER_RW
    sd      t1, 8(t2)                # VA 0x4000_1000 -> user_data_frame (R|W|U|A|D|V)

    la      t1, user_stack_frame
    srli    t1, t1, 12
    slli    t1, t1, 10
    ori     t1, t1, PTE_USER_RW
    sd      t1, 16(t2)               # VA 0x4000_2000 -> user_stack_frame (R|W|U|A|D|V)

    # 写入 satp = (MODE_SV39=8 << 60) | (ASID=1 << 44) | (PA(pt_root) >> 12) 并刷新 TLB
    srli    t0, s0, 12
    li      t1, (8 << 60) | (1 << 44)
    or      t0, t0, t1
    csrw    satp, t0
    sfence.vma zero, zero
    ret

# ==============================================================================
# S-Mode 统一陷阱入口: 处理 Sstc 硬件时钟中断与 U 态系统调用
# ==============================================================================
    .balign 4
s_trap_entry:
    csrrw   sp, sscratch, sp         # 原子交换用户栈 sp 与内核陷阱栈 sscratch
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

    csrr    t0, sscratch             # 保存原用户态 sp 至 TrapFrame[8]
    sd      t0, 8(sp)
    csrr    t0, sepc
    sd      t0, 248(sp)
    csrr    t0, sstatus
    sd      t0, 256(sp)

    csrr    t0, scause
    bltz    t0, .Ls_handle_interrupt

    # 同步异常分支: 仅允许来自 U 态的系统调用 (Exception::EnvCallFromU == 8)
    li      t1, 8
    bne     t0, t1, simos_fail

    # 系统调用返回时跳过 4 字节 ecall 指令
    ld      t0, 248(sp)
    addi    t0, t0, 4
    sd      t0, 248(sp)

    # 递增全局系统调用计数与当前 PCB 系统调用计数
    la      t0, syscall_count
    lw      t1, 0(t0)
    addi    t1, t1, 1
    sw      t1, 0(t0)

    la      t0, current_pcb
    ld      s0, 0(t0)
    ld      t1, PCB_SYSCALLS(s0)
    addi    t1, t1, 1
    sd      t1, PCB_SYSCALLS(s0)

    ld      t0, 128(sp)              # a7 = 系统调用号
    li      t1, SYS_WRITE
    beq     t0, t1, .Lsys_write
    li      t1, SYS_GETPID
    beq     t0, t1, .Lsys_getpid
    li      t1, SYS_GETTIME
    beq     t0, t1, .Lsys_gettime
    li      t1, SYS_EXIT
    beq     t0, t1, .Lsys_exit
    j       simos_fail

# ------------------------------------------------------------------------------
# SYS_WRITE (64): sys_write(fd=a0, buf=a1, len=a2) -> a0 = 实际写出字节数
# ------------------------------------------------------------------------------
.Lsys_write:
    ld      t0, 72(sp)               # 校验 fd == 1 (STDOUT) 或 2 (STDERR)
    li      t1, 1
    beq     t0, t1, 1f
    li      t1, 2
    bne     t0, t1, simos_fail
1:
    ld      s1, 80(sp)               # s1 = 用户虚址指针 buf
    ld      s2, 88(sp)               # s2 = 请求长度 len
    li      t0, 512
    bgtu    s2, t0, simos_fail
    li      t0, USER_SEG_BASE
    bltu    s1, t0, simos_fail
    add     t1, s1, s2
    li      t0, USER_SEG_END
    bgtu    t1, t0, simos_fail

    li      s3, 0
.Lsys_write_loop:
    bgeu    s3, s2, .Lsys_write_done
    # 临时开启 sstatus.SUM 以安全读取 U=1 用户页单字节，随后立即关闭 SUM 门控
    li      t0, SSTATUS_SUM
    csrs    sstatus, t0
    lbu     a0, 0(s1)
    csrc    sstatus, t0
    beqz    a0, .Lsys_write_done
    call    uart_putc
    addi    s1, s1, 1
    addi    s3, s3, 1
    j       .Lsys_write_loop
.Lsys_write_done:
    sd      s3, 72(sp)               # 返回实际输出字节数
    j       s_trap_restore

# ------------------------------------------------------------------------------
# SYS_GETPID (172): sys_getpid() -> a0 = 当前运行进程 PID
# ------------------------------------------------------------------------------
.Lsys_getpid:
    ld      t1, PCB_PID(s0)
    sd      t1, 72(sp)
    j       s_trap_restore

# ------------------------------------------------------------------------------
# SYS_GETTIME (169): sys_gettime(u64 *ts_out_opt) -> a0 = Goldfish RTC 64 位纳秒值
# ------------------------------------------------------------------------------
.Lsys_gettime:
    call    rtc_read_ns
    la      t0, last_rtc_ns
    sd      a0, 0(t0)

    ld      t1, 72(sp)               # 若用户传入非空对齐指针 ts_out_opt，则安全写回用户内存
    beqz    t1, .Lsys_gettime_ret
    andi    t2, t1, 7
    bnez    t2, simos_fail
    li      t2, USER_DATA_VA
    bltu    t1, t2, simos_fail
    addi    t3, t1, 8
    li      t2, USER_SEG_END
    bgtu    t3, t2, simos_fail

    li      t2, SSTATUS_SUM
    csrs    sstatus, t2
    sd      a0, 0(t1)
    csrc    sstatus, t2
.Lsys_gettime_ret:
    sd      a0, 72(sp)
    j       s_trap_restore

# ------------------------------------------------------------------------------
# Sstc 监管态硬件时钟中断处理 (scause = (1 << 63) | 5, 零 M 态陷入)
# ------------------------------------------------------------------------------
.Ls_handle_interrupt:
    andi    t0, t0, 0xFF
    li      t1, 5                    # Interrupt::SupervisorTimer == 5
    bne     t0, t1, simos_fail

    la      t0, sstc_ticks
    lw      t1, 0(t0)
    addi    t1, t1, 1
    sw      t1, 0(t0)

    la      t0, current_pcb
    ld      s0, 0(t0)
    ld      t2, PCB_TICKS(s0)
    addi    t2, t2, 1
    sd      t2, PCB_TICKS(s0)

    # 同步更新 vDSO 共享遥测页中的时钟节拍计数 (供 U 态诊断任务无系统调用观测)
    la      t0, user_data_frame
    sw      t1, 16(t0)

    li      t2, TARGET_SSTC_TICKS
    bge     t1, t2, .Lsstc_disarm

    rdtime  t0
    addi    t0, t0, SSTC_QUANTUM
    csrw    stimecmp, t0             # 更新 stimecmp，硬件立即自动撤销 STIP 挂起位
    j       s_trap_restore

.Lsstc_disarm:
    li      t0, -1
    csrw    stimecmp, t0
    la      a0, msg_sstc_ok
    call    uart_puts

s_trap_restore:
    ld      t0, 248(sp)
    csrw    sepc, t0
    li      t0, (SSTATUS_SPP | SSTATUS_SUM)
    csrc    sstatus, t0
    li      t0, SSTATUS_SPIE
    csrs    sstatus, t0

    addi    t0, sp, TRAPFRAME_SIZE
    csrw    sscratch, t0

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
    ld      sp, 8(sp)
    sret

# ==============================================================================
# 阶段三：SYS_EXIT (93) 回收校验与 SimSBI SRST 优雅关机
# ==============================================================================
.Lsys_exit:
    ld      s1, 72(sp)               # U 态进程退出码 exit_code
    li      t0, TASK_EXITED
    sd      t0, PCB_STATE(s0)
    sd      s1, PCB_EXIT_CODE(s0)

    # 切回内核主栈执行最终全子系统一致性检查
    la      sp, k_boot_stack_top
    li      t0, MIE_STIE
    csrc    sie, t0
    li      t0, -1
    csrw    stimecmp, t0

    bnez    s1, simos_fail           # 1) U 态诊断进程必须以状态码 0 正常退出

    la      t0, syscall_count        # 2) 验证全部 6 次 U 态系统调用均被精确计数
    lw      t1, 0(t0)
    li      t2, 6
    bne     t1, t2, simos_fail

    la      t0, sstc_ticks           # 3) 验证 Sstc stimecmp 完成了至少 2 次抢占节拍
    lw      t1, 0(t0)
    li      t2, TARGET_SSTC_TICKS
    blt     t1, t2, simos_fail

    la      t0, m_trap_count         # 4) 验证 S/U 运行全程 M 态陷入次数严格等于 0
    lw      t1, 0(t0)
    bnez    t1, simos_fail

    la      t0, boot_rtc_ns          # 5) 验证 Goldfish RTC 墙钟时间戳严格单调递增
    ld      t1, 0(t0)
    la      t0, last_rtc_ns
    ld      s2, 0(t0)
    bleu    s2, t1, simos_fail

    la      a0, msg_summary_ok
    call    uart_puts
    mv      a0, s2
    call    uart_put_hex64
    la      a0, msg_newline
    call    uart_puts

    la      a0, msg_pass_banner
    call    uart_puts

    # 调用内置 SimSBI SRST 扩展 (EID = 0x53525354) 干净关机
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

simos_fail:
    la      sp, k_boot_stack_top
    la      a0, msg_fail_banner
    call    uart_puts
    li      a7, SBI_EXT_SRST
    li      a6, 0
    li      a0, 1
    li      a1, 1
    ecall
    csrw    mtvec, zero
    li      a0, 1
    ebreak
1:
    wfi
    j       1b

# ------------------------------------------------------------------------------
# M-Mode 监控与无 SBI 环境关机兜底向量
# ------------------------------------------------------------------------------
    .balign 4
m_trap_monitor:
    li      t0, SBI_EXT_SRST
    beq     a7, t0, .Lm_srst_halt
    la      t0, m_trap_count
    lw      t1, 0(t0)
    addi    t1, t1, 1
    sw      t1, 0(t0)
.Lm_srst_halt:
    csrw    mtvec, zero
    mv      a0, a1
    ebreak

# ==============================================================================
# 内核外设驱动辅助例程: Goldfish RTC 64 位读取与 NS16550A UART 串口输出
# ==============================================================================
rtc_read_ns:
    li      t0, RTC_BASE
    lwu     t1, RTC_TIME_LOW(t0)     # 读取 TIME_LOW 同时在硬件内原子锁存 TIME_HIGH
    lwu     t2, RTC_TIME_HIGH(t0)
    slli    t2, t2, 32
    or      a0, t1, t2
    ret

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

uart_put_hex64:
    addi    sp, sp, -32
    sd      ra, 24(sp)
    sd      s4, 16(sp)
    sd      s5, 8(sp)
    mv      s4, a0
    li      s5, 60
1:
    srl     a0, s4, s5
    andi    a0, a0, 0x0F
    li      t0, 10
    blt     a0, t0, 2f
    addi    a0, a0, ('a' - 10)
    j       3f
2:
    addi    a0, a0, '0'
3:
    call    uart_putc
    addi    s5, s5, -4
    bgez    s5, 1b
    ld      s5, 8(sp)
    ld      s4, 16(sp)
    ld      ra, 24(sp)
    addi    sp, sp, 32
    ret

# ==============================================================================
# 阶段四：独立 4 KiB 对齐的 U-Mode 诊断任务代码页 (映射于 VA = 0x4000_0000, U = 1)
# ==============================================================================
    .balign 4096
user_code_page:
    # 检验当前 PC 确实运行于隔离 U 态虚存段 0x4000_0000
    auipc   t0, 0
    srli    t0, t0, 12
    li      t1, (USER_CODE_VA >> 12)
    bne     t0, t1, .Lu_fail

    li      s0, USER_DATA_VA

    # [Syscall 1] SYS_WRITE(64): 从 U 态只读代码页输出启动诊断消息
    li      a0, 1
    la      a1, u_msg_start
    addi    a2, zero, (u_msg_start_end - u_msg_start)
    li      a7, SYS_WRITE
    ecall
    addi    t0, zero, (u_msg_start_end - u_msg_start)
    bne     a0, t0, .Lu_fail

    # [Syscall 2] SYS_GETPID(172): 获取进程 PID 并验证等于 INIT_TASK_PID (1)
    li      a7, SYS_GETPID
    ecall
    li      t0, INIT_TASK_PID
    bne     a0, t0, .Lu_fail
    sd      a0, 0(s0)

    # [Syscall 3] SYS_GETTIME(169): 传入用户缓冲区 0x4000_1008 获取首次 RTC 纳秒时间
    addi    a0, s0, 8
    li      a7, SYS_GETTIME
    ecall
    beqz    a0, .Lu_fail
    ld      t0, 8(s0)
    bne     a0, t0, .Lu_fail         # 验证内核 copy_to_user 写入值与寄存器返回值完全一致
    ld      t1, 24(s0)               # 对比内核启动时记录的 boot_rtc_ns
    bleu    a0, t1, .Lu_fail
    mv      s2, a0                   # s2 保存首次用户态时间戳

    # 在调用者/被调用者保存寄存器中装入哨兵魔数，等待 Sstc 异步时钟抢占至少触发 2 次
    li      s3, 0x53494D4F535F5631   # "SIMOS_V1"
    li      t4, 0x5A5AA5A512345678
    li      t5, 40000                # 有界看门狗上限防止异常死锁
.Lu_wait_sstc_preempt:
    lw      t0, 16(s0)               # 读取 vDSO 共享页中的 sstc_ticks
    li      t1, TARGET_SSTC_TICKS
    bge     t0, t1, .Lu_preempt_verified
    addi    t5, t5, -1
    bnez    t5, .Lu_wait_sstc_preempt
    j       .Lu_fail

.Lu_preempt_verified:
    # 校验异步 Sstc 时钟中断抢占并恢复后，U 态调用者与被调用者保存寄存器保持一致
    li      t0, 0x53494D4F535F5631
    bne     s3, t0, .Lu_fail
    li      t0, 0x5A5AA5A512345678
    bne     t4, t0, .Lu_fail

    # [Syscall 4] SYS_GETTIME(169): 再次读取 Goldfish RTC，校验跨时钟节拍后时间严格推进
    li      a0, 0
    li      a7, SYS_GETTIME
    ecall
    bleu    a0, s2, .Lu_fail

    # [Syscall 5] SYS_WRITE(64): 输出 U 态全项自检通过日志
    li      a0, 1
    la      a1, u_msg_done
    addi    a2, zero, (u_msg_done_end - u_msg_done)
    li      a7, SYS_WRITE
    ecall
    addi    t0, zero, (u_msg_done_end - u_msg_done)
    bne     a0, t0, .Lu_fail

    # [Syscall 6] SYS_EXIT(93): 正常退出返回 S 态内核完成终审关机
    li      a0, 0
    li      a7, SYS_EXIT
    ecall

.Lu_fail:
    li      a0, 1
    li      a7, SYS_EXIT
    ecall

u_msg_start:
    .ascii "[SimOS U-Task] PID=1 running at U-VA 0x40000000: testing syscalls & Sstc...\n"
u_msg_start_end:
u_msg_done:
    .ascii "[SimOS U-Task] Verified SYS_WRITE(64), SYS_GETPID(172), SYS_GETTIME(169) & Sstc!\n"
u_msg_done_end:
    .balign 4096

# ==============================================================================
# 内核只读字符串常量段 (.rodata) 与未初始化页表/栈空间 (.bss)
# ==============================================================================
.section .rodata
msg_boot_banner:
    .asciz "[SimOS v1.0] Booting on SimCore RV64...\n"
msg_rtc_boot:
    .asciz "[SimOS RTC]  Goldfish RTC (0x00101000) boot timestamp ns = 0x"
msg_sv39_ok:
    .asciz "[SimOS MMU]  Sv39 3-level page tables active (Kernel + High-VA + UART0 + RTC + U-Task).\n"
msg_sstc_ok:
    .asciz "[SimOS Sstc] Direct stimecmp S-Timer preemptions serviced in S-mode (0 M-traps).\n"
msg_summary_ok:
    .asciz "[SimOS Check] U-Task exited(0), 6 syscalls, RTC final ns = 0x"
msg_newline:
    .asciz "\n"
msg_pass_banner:
    .asciz "[PASS] SimOS v1.0: Integrated Sv39 + Sstc + RTC + U-Mode Syscall Kernel Verified!\n"
msg_fail_banner:
    .asciz "[FAIL] SimOS v1.0: Subsystem invariant or syscall verification failed!\n"

.section .bss
    .balign 8
boot_rtc_ns:
    .quad 0
last_rtc_ns:
    .quad 0
current_pcb:
    .quad 0
syscall_count:
    .word 0
sstc_ticks:
    .word 0
m_trap_count:
    .word 0

    .balign 16
pcb_init_task:
    .space PCB_SIZE

    .balign 4096
pt_root:
    .space 4096
pt_l1_mmio:
    .space 4096
pt_l0_rtc:
    .space 4096
pt_l0_uart:
    .space 4096
pt_l1_kern:
    .space 4096
pt_l0_kern:
    .space 4096
pt_l1_user:
    .space 4096
pt_l0_user:
    .space 4096

user_data_frame:
    .space 4096
user_stack_frame:
    .space 4096

    .balign 16
k_boot_stack_bottom:
    .space 4096
k_boot_stack_top:
k_trap_stack_bottom:
    .space 4096
k_trap_stack_top:
