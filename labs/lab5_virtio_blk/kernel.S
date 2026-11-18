# ==============================================================================
# SimCore Teaching OS — Lab 5: VirtIO-MMIO v2 Split Virtqueue Block Driver
# 复旦大学 SimCore 教学实验五：VirtIO-MMIO v2 块设备三段式描述符链 DMA 读写校验
# ==============================================================================
# VirtIO-MMIO v2 寄存器 (基址 0x1000_1000):
#   +0x000 MagicValue (0x74726976) | +0x004 Version (2) | +0x008 DeviceID (2)
#   +0x030 QueueSel | +0x038 QueueNum | +0x044 QueueReady | +0x050 QueueNotify
#   +0x060 InterruptStatus | +0x064 InterruptAck | +0x070 Status
#   +0x080/084 QueueDesc   | +0x090/094 QueueDriver (Avail) | +0x0A0/0A4 QueueDevice (Used)
# ==============================================================================

.equ UART0_BASE,          0x10000000
.equ UART_THR,            0x00
.equ UART_LSR,            0x05
.equ LSR_THR_EMPTY,       0x20

.equ VIRTIO0_BASE,        0x10001000
.equ VIRTIO_MAGIC,        0x74726976
.equ VIRTIO_MMIO_MAGIC,   0x000
.equ VIRTIO_MMIO_VERSION, 0x004
.equ VIRTIO_MMIO_DEVID,   0x008
.equ VIRTIO_MMIO_QSEL,    0x030
.equ VIRTIO_MMIO_QNUMMAX, 0x034
.equ VIRTIO_MMIO_QNUM,    0x038
.equ VIRTIO_MMIO_QREADY,  0x044
.equ VIRTIO_MMIO_QNOTIFY, 0x050
.equ VIRTIO_MMIO_INTSTAT, 0x060
.equ VIRTIO_MMIO_INTACK,  0x064
.equ VIRTIO_MMIO_STATUS,  0x070
.equ VIRTIO_MMIO_DESCLO,  0x080
.equ VIRTIO_MMIO_DESCHI,  0x084
.equ VIRTIO_MMIO_AVAILLO, 0x090
.equ VIRTIO_MMIO_AVAILHI, 0x094
.equ VIRTIO_MMIO_USEDLO,  0x0A0
.equ VIRTIO_MMIO_USEDHI,  0x0A4

.equ STATUS_ACK,          1
.equ STATUS_DRIVER,       2
.equ STATUS_DRIVER_OK,    4
.equ STATUS_FEATURES_OK,  8

.equ VIRTQ_SIZE,          8
.equ DESC_F_NEXT,         1
.equ DESC_F_WRITE,        2
.equ VIRTIO_BLK_T_IN,     0
.equ VIRTIO_BLK_T_OUT,    1
.equ SECTOR_BYTES,        512
.equ SBI_EXT_SRST,        0x53525354

.section .text
.globl _start

_start:
    la      sp, boot_stack_top

    la      a0, msg_init
    call    uart_puts

    # 1. 探测 VirtIO-MMIO v2 块设备身份标识
    li      s0, VIRTIO0_BASE
    lwu     t0, VIRTIO_MMIO_MAGIC(s0)
    li      t1, VIRTIO_MAGIC
    bne     t0, t1, lab5_fail

    lwu     t0, VIRTIO_MMIO_VERSION(s0)
    li      t1, 2
    bne     t0, t1, lab5_fail

    lwu     t0, VIRTIO_MMIO_DEVID(s0)
    li      t1, 2
    bne     t0, t1, lab5_fail

    # 2. 执行 OASIS VirtIO 1.0/1.2 设备状态机握手
    sw      zero, VIRTIO_MMIO_STATUS(s0)                 # Reset = 0
    li      t0, STATUS_ACK
    sw      t0, VIRTIO_MMIO_STATUS(s0)                   # ACKNOWLEDGE
    ori     t0, t0, STATUS_DRIVER
    sw      t0, VIRTIO_MMIO_STATUS(s0)                   # DRIVER
    ori     t0, t0, STATUS_FEATURES_OK
    sw      t0, VIRTIO_MMIO_STATUS(s0)                   # FEATURES_OK

    # 3. 配置 Split Virtqueue #0 (容量 8，注册 Desc / Avail / Used 物理基址)
    sw      zero, VIRTIO_MMIO_QSEL(s0)
    lwu     t1, VIRTIO_MMIO_QNUMMAX(s0)
    li      t2, VIRTQ_SIZE
    bltu    t1, t2, lab5_fail
    sw      t2, VIRTIO_MMIO_QNUM(s0)

    la      t1, vq_desc
    sw      t1, VIRTIO_MMIO_DESCLO(s0)
    srli    t1, t1, 32
    sw      t1, VIRTIO_MMIO_DESCHI(s0)

    la      t1, vq_avail
    sw      t1, VIRTIO_MMIO_AVAILLO(s0)
    srli    t1, t1, 32
    sw      t1, VIRTIO_MMIO_AVAILHI(s0)

    la      t1, vq_used
    sw      t1, VIRTIO_MMIO_USEDLO(s0)
    srli    t1, t1, 32
    sw      t1, VIRTIO_MMIO_USEDHI(s0)

    li      t1, 1
    sw      t1, VIRTIO_MMIO_QREADY(s0)

    ori     t0, t0, STATUS_DRIVER_OK
    sw      t0, VIRTIO_MMIO_STATUS(s0)                   # DRIVER_OK

    # 4. 构造 512 字节测试扇区载荷 tx_sector_buf 并计算期望校验和 s2
    la      t0, tx_sector_buf
    la      t1, rx_sector_buf
    li      t2, 0                                        # byte index i = 0
    li      t3, SECTOR_BYTES
    li      s2, 0                                        # expected checksum
.Lfill_buf:
    # pattern[i] = ((i * 37) ^ 0xA5) & 0xFF
    li      t4, 37
    mul     t4, t2, t4
    xori    t4, t4, 0xA5
    andi    t4, t4, 0xFF
    sb      t4, 0(t0)
    sb      zero, 0(t1)                                  # 清空接收缓冲区
    add     s2, s2, t4
    addi    t0, t0, 1
    addi    t1, t1, 1
    addi    t2, t2, 1
    blt     t2, t3, .Lfill_buf

    # ==========================================================================
    # 5. 提交请求 #1: VIRTIO_BLK_T_OUT (1) 将 tx_sector_buf 写入磁盘第 0 扇区
    # ==========================================================================
    la      t0, blk_req_hdr
    li      t1, VIRTIO_BLK_T_OUT
    sw      t1, 0(t0)                                    # req_type = OUT (1)
    sw      zero, 4(t0)                                  # reserved = 0
    sd      zero, 8(t0)                                  # sector = 0

    la      t1, blk_req_status
    li      t2, 0xFF
    sb      t2, 0(t1)                                    # 预置非法状态以验证设备回写 0

    # 组装 3 段式描述符链: Desc[0](Hdr) -> Desc[1](TxBuf) -> Desc[2](Status)
    la      t2, vq_desc
    # Desc[0]: Header (16B, NEXT -> 1)
    sd      t0, 0(t2)
    li      t3, 16
    sw      t3, 8(t2)
    li      t3, DESC_F_NEXT
    sh      t3, 12(t2)
    li      t3, 1
    sh      t3, 14(t2)

    # Desc[1]: Data (512B, Device-Read, NEXT -> 2)
    la      t4, tx_sector_buf
    sd      t4, 16(t2)
    li      t3, SECTOR_BYTES
    sw      t3, 24(t2)
    li      t3, DESC_F_NEXT
    sh      t3, 28(t2)
    li      t3, 2
    sh      t3, 30(t2)

    # Desc[2]: Status (1B, Device-Write)
    sd      t1, 32(t2)
    li      t3, 1
    sw      t3, 40(t2)
    li      t3, DESC_F_WRITE
    sh      t3, 44(t2)
    sh      zero, 46(t2)

    # 发布至 Avail Ring 槽位 0 并写 QueueNotify 触发 DMA
    la      t4, vq_avail
    sh      zero, 4(t4)                                  # avail.ring[0] = head 0
    fence   rw, rw
    li      t3, 1
    sh      t3, 2(t4)                                    # avail.idx = 1
    sw      zero, VIRTIO_MMIO_QNOTIFY(s0)

    # 轮询 Used Ring 确认请求 #1 完成且状态字节 == 0 (VIRTIO_BLK_S_OK)
    la      t5, vq_used
.Lwait_write:
    lhu     t3, 2(t5)
    li      t4, 1
    bltu    t3, t4, .Lwait_write

    lbu     t3, 0(t1)
    bnez    t3, lab5_fail
    lwu     t3, VIRTIO_MMIO_INTSTAT(s0)
    sw      t3, VIRTIO_MMIO_INTACK(s0)

    la      a0, msg_wrote
    call    uart_puts

    # ==========================================================================
    # 6. 提交请求 #2: VIRTIO_BLK_T_IN (0) 从磁盘第 0 扇区读回至独立 rx_sector_buf
    # ==========================================================================
    la      t0, blk_req_hdr
    li      t1, VIRTIO_BLK_T_IN
    sw      t1, 0(t0)                                    # req_type = IN (0)
    sw      zero, 4(t0)
    sd      zero, 8(t0)                                  # sector = 0

    la      t1, blk_req_status
    li      t2, 0xFF
    sb      t2, 0(t1)

    # 更新 Desc[1] 指向 rx_sector_buf 且设置 DESC_F_NEXT | DESC_F_WRITE (设备写内存!)
    la      t2, vq_desc
    la      t4, rx_sector_buf
    sd      t4, 16(t2)
    li      t3, SECTOR_BYTES
    sw      t3, 24(t2)
    li      t3, (DESC_F_NEXT | DESC_F_WRITE)
    sh      t3, 28(t2)
    li      t3, 2
    sh      t3, 30(t2)

    # 发布至 Avail Ring 槽位 1 (avail.idx = 2) 并通知设备
    la      t4, vq_avail
    sh      zero, 6(t4)                                  # avail.ring[1] = head 0
    fence   rw, rw
    li      t3, 2
    sh      t3, 2(t4)                                    # avail.idx = 2
    sw      zero, VIRTIO_MMIO_QNOTIFY(s0)

    la      t5, vq_used
.Lwait_read:
    lhu     t3, 2(t5)
    li      t4, 2
    bltu    t3, t4, .Lwait_read

    lbu     t3, 0(t1)
    bnez    t3, lab5_fail
    lwu     t3, VIRTIO_MMIO_INTSTAT(s0)
    sw      t3, VIRTIO_MMIO_INTACK(s0)

    # ==========================================================================
    # 7. 逐字节比对 tx_sector_buf 与 rx_sector_buf 并核验 512B 累加校验和
    # ==========================================================================
    la      t0, tx_sector_buf
    la      t1, rx_sector_buf
    li      t2, 0
    li      t3, SECTOR_BYTES
    li      s3, 0                                        # actual rx checksum
.Lverify_loop:
    lbu     t4, 0(t0)
    lbu     t5, 0(t1)
    bne     t4, t5, lab5_fail
    add     s3, s3, t5
    addi    t0, t0, 1
    addi    t1, t1, 1
    addi    t2, t2, 1
    blt     t2, t3, .Lverify_loop

    bne     s2, s3, lab5_fail

    la      a0, msg_pass
    call    uart_puts

    li      a7, SBI_EXT_SRST
    li      a6, 0
    li      a0, 0
    li      a1, 0
    ecall
    li      a0, 0
    ebreak

lab5_fail:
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
msg_init:
    .asciz "[SimCore Lab5] Probing VirtIO-MMIO v2 Block controller at 0x10001000...\n"
msg_wrote:
    .asciz "[SimCore Lab5] Sector 0 DMA write (VIRTIO_BLK_T_OUT, 512B) completed.\n"
msg_pass:
    .asciz "[PASS] Lab5: VirtIO-MMIO Block Sector R/W Checksum Verified!\n"
msg_fail:
    .asciz "[FAIL] Lab5: VirtIO-MMIO handshake, DMA status, or sector checksum error!\n"

.section .bss
    .balign 16
vq_desc:
    .space (16 * VIRTQ_SIZE)
    .balign 16
vq_avail:
    .space 32
    .balign 16
vq_used:
    .space 128

    .balign 16
blk_req_hdr:
    .space 16
blk_req_status:
    .space 8

    .balign 16
tx_sector_buf:
    .space SECTOR_BYTES
rx_sector_buf:
    .space SECTOR_BYTES

    .balign 16
boot_stack_bottom:
    .space 4096
boot_stack_top:
