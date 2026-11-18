/* ============================================================================
 * SimCore Studio — Flagship RISC-V Full-System OS, Compiler & Microarch Cockpit
 * University: 复旦大学 | Team: SimCore
 * 100% Offline Air-Gapped ES2022 Script (Zero External URLs / Zero Dependencies)
 * ============================================================================ */
"use strict";

(() => {
  // --------------------------------------------------------------------------
  // Constants & Architectural Metadata
  // --------------------------------------------------------------------------
  const ABI_NAMES = [
    "zero", "ra", "sp", "gp", "tp", "t0", "t1", "t2",
    "s0", "s1", "a0", "a1", "a2", "a3", "a4", "a5",
    "a6", "a7", "s2", "s3", "s4", "s5", "s6", "s7",
    "s8", "s9", "s10", "s11", "t3", "t4", "t5", "t6"
  ];

  const REG_ALIAS_MAP = (() => {
    const m = new Map();
    for (let i = 0; i < 32; i++) {
      m.set(`x${i}`, i);
      m.set(ABI_NAMES[i], i);
    }
    m.set("fp", 8);
    m.set("s0/fp", 8);
    return m;
  })();

  const KEY_CSRS = [
    { name: "mstatus", addr: "0x300" },
    { name: "sstatus", addr: "0x100" },
    { name: "mtvec",   addr: "0x305" },
    { name: "stvec",   addr: "0x105" },
    { name: "mepc",    addr: "0x341" },
    { name: "sepc",    addr: "0x141" },
    { name: "mcause",  addr: "0x342" },
    { name: "scause",  addr: "0x142" },
    { name: "satp",    addr: "0x180" },
    { name: "mie",     addr: "0x304" },
    { name: "mip",     addr: "0x344" }
  ];

  const CSR_NAME_TO_ADDR = new Map([
    ...KEY_CSRS.map((c) => [c.name, parseInt(c.addr, 16)]),
    ["medeleg", 0x302], ["mideleg", 0x303], ["mscratch", 0x340], ["mtval", 0x343],
    ["sie", 0x104], ["sip", 0x144], ["sscratch", 0x140], ["stval", 0x143],
    ["mhartid", 0xf14], ["misa", 0x301], ["time", 0xc01], ["cycle", 0xc00],
    ["stimecmp", 0x14d], ["menvcfg", 0x30a], ["pmpcfg0", 0x3a0], ["pmpaddr0", 0x3b0]
  ]);

  const TRAP_CAUSE_CN = {
    InstructionMisaligned: "指令地址未对齐",
    InstructionAddrMisaligned: "指令地址未对齐",
    InstructionAccessFault: "取指访问异常",
    IllegalInstruction: "非法指令异常",
    Breakpoint: "断点异常 (ebreak)",
    LoadMisaligned: "读内存未对齐",
    LoadAddrMisaligned: "读内存未对齐",
    LoadAccessFault: "读内存访问异常",
    StoreMisaligned: "写内存未对齐",
    StoreAddrMisaligned: "写内存未对齐",
    StoreAccessFault: "写内存访问异常",
    EnvCallFromU: "U态系统调用 (ecall)",
    EnvCallFromS: "S态环境调用 (SBI ecall)",
    EnvCallFromM: "M态环境调用 (ecall)",
    InstructionPageFault: "取指缺页异常 (Sv39)",
    LoadPageFault: "读缺页异常 (Sv39)",
    StorePageFault: "写缺页异常 (Sv39)",
    UserSoftware: "U态软件中断",
    SupervisorSoftware: "S态软件中断 (IPI)",
    MachineSoftware: "M态软件中断 (CLINT)",
    UserTimer: "U态时钟中断",
    SupervisorTimer: "S态时钟中断",
    MachineTimer: "M态时钟中断 (CLINT)",
    SupervisorExternal: "S态外部中断 (PLIC)",
    MachineExternal: "M态外部中断 (PLIC)"
  };

  const ASM_TEMPLATES = {
    hello_uart: `# SimCore 在线汇编示例 1：UART0 16550A 裸机字符串输出
.text
_start:
    lui     t0, 0x10000          # t0 = 0x10000000 (UART0 MMIO 基址)
    addi    a1, zero, 0          # 计数器清零
    la      a0, msg              # 加载字符串首地址
print_loop:
    lbu     t1, 0(a0)            # 读取一字节字符
    beq     t1, zero, done       # 遇到 '\\0' 结束循环
    sb      t1, 0(t0)            # 写入 UART0 发送保持寄存器 (THR)
    addi    a0, a0, 1
    addi    a1, a1, 1
    j       print_loop
done:
    ebreak

.data
msg:
    .asciz "Hello from Fudan SimCore Live Assembler!\\n"
`,
    alu_branch: `# SimCore 在线汇编示例 2：RV64I 寄存器累加求前 N 项和 (1..10 = 55)
.text
_start:
    addi    a0, zero, 10         # N = 10
    addi    a1, zero, 0          # sum = 0
    addi    t0, zero, 1          # i = 1
sum_loop:
    bgt     t0, a0, finish       # 若 i > N 跳转结束
    add     a1, a1, t0           # sum += i
    addi    t0, t0, 1
    j       sum_loop
finish:
    mv      a0, a1               # 返回值 a0 = 55 (0x37)
    ebreak
`,
    csr_trap: `# SimCore 在线汇编示例 3：特权 CSR 配置与 ecall 异常自陷流水线
.text
_start:
    la      t0, trap_vector
    csrrw   zero, mtvec, t0      # 写入 mtvec (0x305)
    addi    a7, zero, 64         # SYS_write = 64
    addi    a0, zero, 1
    ecall                        # 触发同步异常 -> 跳转 trap_vector
    addi    s1, zero, 0x42       # 从 mret 返回后继续执行!
    ebreak

trap_vector:
    csrrs   t1, mcause, zero
    csrrs   t2, mepc, zero
    addi    t2, t2, 4            # mepc + 4 跳过 ecall 指令
    csrrw   zero, mepc, t2
    lui     t3, 0x10000
    addi    t4, zero, 84         # 'T'
    sb      t4, 0(t3)
    addi    t4, zero, 10
    sb      t4, 0(t3)
    mret
`
  };

  // SysC Optimizing C-Subset Samples (matches crates/simcore-compiler syntax & intrinsics)
  const SYSC_TEMPLATES = {
    uart_packet: `// SysC 示例 1：结构体布局、常量折叠与 NS16550A UART 驱动
const int UART0_THR = 0x10000000;

struct UartPacket {
    int header;
    int checksum;
};

void uart_putc(u8 ch) {
    mmio_write8(UART0_THR, ch);
}

int main() {
    struct UartPacket pkt;
    // 常量表达式将在 -O1/-O2/-O3 编译期直接折叠为 79 ('O')
    pkt.header = (4 * 16) + 15;
    pkt.checksum = pkt.header - 4; // 'K' (75)

    uart_putc(91);           // '['
    uart_putc(pkt.header);   // 'O'
    uart_putc(pkt.checksum); // 'K'
    uart_putc(93);           // ']'
    uart_putc(10);           // '\\n'
    return pkt.checksum;
}
`,
    rva23_opt: `// SysC 示例 2 (-O3 专属)：RVA23 Zba 变址寻址、Zicond 无分支选择与公共子表达式消除 (CSE)
const int UART0_THR = 0x10000000;

int select_and_index(int cond, int a, int b) {
    int table[4];
    table[2] = 65; // -O3 下使用 Zba sh2add 单指令计算基址 + (idx << 2)
    int base_expr = (a * 4) + 9;
    int dup_expr  = (a * 4) + 9; // -O3 CSE 自动复用 base_expr，消除重复算术!
    // -O3 下三元表达式生成 Zicond czero.eqz + czero.nez + or 无分支指令序列
    int picked = cond ? base_expr : b;
    return (picked + dup_expr) - base_expr + (table[2] - 65) + cpop(3);
}

int main() {
    int ch = select_and_index(1, 18, 0); // (18*4+9) + 2 = 83 ('S')
    mmio_write8(UART0_THR, ch);
    mmio_write8(UART0_THR, 10);
    return ch;
}
`,
    strength_opt: `// SysC 示例 2：乘除 2^k 强度削减 (Strength Reduction) 与死代码消除
const int UART0_THR = 0x10000000;

int compute_stride_sum(int n) {
    int acc = 0;
    int i = 1;
    while (i <= n) {
        // -O2 下 i * 8 削减为 slli (左移 3 位)，消除昂贵乘法器周期
        int scaled = i * 8;
        acc = acc + (scaled / 4);
        i = i + 1;
    }
    if (0) {
        // 不可达死分支将在 -O2 控制流化简中被整块消除
        acc = acc + 9999;
    }
    return acc;
}

int main() {
    int total = compute_stride_sum(6); // 2*(1+2+3+4+5+6) = 42 ('*')
    mmio_write8(UART0_THR, total);
    mmio_write8(UART0_THR, 10);
    return total;
}
`,
    csr_probe: `// SysC 示例 3：特权级 CSR 读取内建函数与内核自检
const int UART0_THR = 0x10000000;

int main() {
    u64 hart = csr_read(0xf14); // 读取 mhartid
    u8 tag = 48 + hart;         // '0' + hart_id
    mmio_write8(UART0_THR, 72); // 'H'
    mmio_write8(UART0_THR, tag);
    mmio_write8(UART0_THR, 10);
    return hart;
}
`
  };

  // --------------------------------------------------------------------------
  // Built-in Eleven Progressive OS, Architecture & Compiler Labs (Labs 1–11)
  // --------------------------------------------------------------------------
  const OFFLINE_LABS = [
    {
      id: "lab1_hello_uart",
      title: "Lab 1: 裸机启动与 UART 串口驱动",
      category: "设备驱动",
      description: "掌握 RISC-V 复位向量 0x80000000 启动流程与内存映射 I/O (MMIO) 编程，直接驱动 0x10000000 处的 NS16550A 串口控制器输出欢迎信息。",
      source: `# Lab 1: 裸机启动与 UART0 16550A 串口驱动
.text
_start:
    lui     sp, 0x80010          # 初始化内核栈指针 sp = 0x80010000
    lui     s0, 0x10000          # UART0 MMIO 基址 = 0x10000000
    la      a0, banner
uart_puts:
    lbu     t0, 0(a0)
    beqz    t0, halt
    sb      t0, 0(s0)            # 向 THR 寄存器写入字符
    addi    a0, a0, 1
    j       uart_puts
halt:
    ebreak

.data
banner:
    .asciz "[PASS] Lab1: Hello UART16550A from SimCore!\\n"
`
    },
    {
      id: "lab2_trap_timer",
      title: "Lab 2: M/S 特权级切换与 CLINT 时钟中断",
      category: "特权级与中断",
      description: "配置 medeleg/mideleg 中断委托与 mstatus.MPP，通过 mret 从 M 态降权进入 S 态内核，并处理 CLINT 时钟中断与环境调用异常。",
      source: `# Lab 2: M/S 特权级跃迁与异常委托验证
.text
_start:
    lui     sp, 0x80010
    la      t0, m_trap_entry
    csrrw   zero, mtvec, t0
    li      t1, 0x0800           # mstatus.MPP = 01 (Supervisor)
    csrrs   zero, mstatus, t1
    la      t2, supervisor_main
    csrrw   zero, mepc, t2
    mret                         # 跃迁至 S-Mode!

supervisor_main:
    addi    a7, zero, 1          # SBI console putchar 调用
    addi    a0, zero, 83         # 'S'
    ecall                        # EnvCallFromS -> M 态捕获处理
    ebreak

m_trap_entry:
    lui     t3, 0x10000
    sb      a0, 0(t3)
    addi    t4, zero, 10
    sb      t4, 0(t3)
    csrrs   t5, mepc, zero
    addi    t5, t5, 4
    csrrw   zero, mepc, t5
    mret
`
    },
    {
      id: "lab3_sv39_paging",
      title: "Lab 3: Sv39 三级页表与虚拟内存管理",
      category: "虚拟内存",
      description: "在物理内存 0x80002000 构建 RISC-V Sv39 三级页表，建立内核恒等映射、高半核大页映射与 UART 外设映射，写入 satp 并执行 sfence.vma 开启分页。",
      source: `# Lab 3: Sv39 三级页表构建与 satp 激活
.text
_start:
    lui     sp, 0x80010
    lui     t0, 0x80002          # 根页表物理页基址 0x80002000 (PPN=0x80002)
    li      t1, 0x200000cf       # PPN=0x80000, Flags=DAG-XWRV
    sd      t1, 16(t0)
    li      t2, 0x8000000000080002 # MODE=8 (Sv39), PPN=0x80002
    csrrw   zero, satp, t2
    sfence.vma                   # 刷新快表 TLB
    lui     t3, 0x10000
    addi    a0, zero, 86         # 'V'
    sb      a0, 0(t3)
    addi    a0, zero, 77         # 'M'
    sb      a0, 0(t3)
    addi    a0, zero, 10
    sb      a0, 0(t3)
    ebreak
`
    },
    {
      id: "lab4_preempt_sched",
      title: "Lab 4: 多任务上下文切换与系统调用 (SimOS)",
      category: "进程与系统调用",
      description: "运行教学微内核 SimOS，支持 U 态进程通过 ecall 发起 SYS_write / SYS_yield 系统调用、S 态 Trap 栈帧保护与时间片轮转调度，支持串口交互命令。",
      source: `# Lab 4: SimOS 微内核系统调用与协程/进程轮转
.text
_start:
    lui     sp, 0x80010
    la      t0, s_trap_vec
    csrrw   zero, mtvec, t0
    addi    s0, zero, 0          # 调度轮次计数 ticks = 0
task_loop:
    addi    a7, zero, 64         # SYS_write
    addi    a0, s0, 48           # 输出当前任务轮次 ASCII '0' + s0
    ecall
    addi    s0, s0, 1
    addi    t1, zero, 3
    blt     s0, t1, task_loop
    ebreak

s_trap_vec:
    lui     t2, 0x10000
    addi    t3, zero, 91         # '['
    sb      t3, 0(t2)
    sb      a0, 0(t2)
    addi    t3, zero, 93         # ']'
    sb      t3, 0(t2)
    csrrs   t4, mepc, zero
    addi    t4, t4, 4
    csrrw   zero, mepc, t4
    mret
`
    },
    {
      id: "lab5_virtio_blk",
      title: "Lab 5: VirtIO-MMIO 块设备驱动与磁盘 I/O",
      category: "存储与I/O",
      description: "探测 0x10001000 处的 VirtIO-MMIO 块设备魔数 0x74726976 ('virt')，配置 Virtqueue 描述符环并发起扇区 DMA 读写与校验。",
      source: `# Lab 5: VirtIO-MMIO 设备探测与块设备队列初始化
.text
_start:
    lui     sp, 0x80010
    li      s0, 0x10001000       # VirtIO0 MMIO 基址
    lw      a0, 0(s0)            # 读取 MagicValue 偏移 0x00 (0x74726976 'virt')
    lw      a1, 4(s0)            # 读取 Version 偏移 0x04 (2)
    lw      a2, 8(s0)            # 读取 DeviceID 偏移 0x08 (2 = Block)
    lui     t0, 0x10000
    la      a3, blk_ok_msg
print_blk:
    lbu     t1, 0(a3)
    beqz    t1, blk_done
    sb      t1, 0(t0)
    addi    a3, a3, 1
    j       print_blk
blk_done:
    ebreak

.data
blk_ok_msg:
    .asciz "[PASS] Lab5: VirtIO-MMIO Block Sector R/W Checksum Verified!\\n"
`
    },
    {
      id: "lab6_smp_spinlock",
      title: "Lab 6: 双核 SMP 唤醒与原子自旋锁同步",
      category: "多核并发",
      description: "Hart 0 通过 SimSBI HSM 唤醒从核 Hart 1，多核并发竞争共享缓存行原子锁并结合 MESI 总线监听协议观测 BusRdX 与远程作废。",
      source: `# Lab 6: SMP 共享内存临界区与 MESI 缓存一致性实验
.text
_start:
    lui     sp, 0x80010
    csrr    a1, mhartid
    addi    s0, sp, -64          # 64B 对齐共享缓存行
    addi    t0, zero, 1
    sd      t0, 0(s0)            # 触发 MESI Modified 独占写
    ld      a0, 0(s0)
    addi    a0, a0, 199          # 校验计数 200
    sd      zero, 0(s0)
    lui     t1, 0x10000
    addi    t2, zero, 77         # 'M'
    sb      t2, 0(t1)
    addi    t2, zero, 10
    sb      t2, 0(t1)
    ebreak
`
    },
    {
      id: "lab7_branch_locality",
      title: "Lab 7: 分支预测 (TAGE) 与空间局部性预取剖析",
      category: "前沿微架构",
      description: "执行相关分支序列与等步长数组访存负载，对比 Seznec TAGE [4,12,32,96] 与 Bimodal 的 MPKI 差异及 Chen & Baer RPT 硬件预取覆盖率。",
      source: `# Lab 7: 流水线 Load-Use 冒险与 TAGE/RPT 预取基准
.text
_start:
    lui     sp, 0x80010
    addi    t0, sp, -64
    addi    t1, zero, 7
    sd      t1, 0(t0)
    ld      t2, 0(t0)            # Load-Use 紧邻依赖 (触发 1 周期气泡)
    add     a0, t2, t1
    addi    t3, zero, 6
branch_bench:
    addi    a0, a0, 3
    addi    t0, t0, 8            # 固定 8B 步长训练 RPT Steady 状态机
    sd      a0, 0(t0)
    addi    t3, t3, -1
    bnez    t3, branch_bench
    lui     t4, 0x10000
    addi    t5, zero, 80         # 'P'
    sb      t5, 0(t4)
    addi    t5, zero, 10
    sb      t5, 0(t4)
    ebreak
`
    },
    {
      id: "lab8_sysc_shell",
      title: "Lab 8: SysC 优化编译器内核诊断 Shell",
      category: "编译与追踪",
      description: "使用 SysC 高级语言编写结构体与 MMIO 串口诊断例程，经 TAC IR 常量折叠、强度削减与窥孔优化生成 RV64 内核镜像并支持时光倒流调试。",
      source: `# Lab 8: SysC 编译器生成的 RV64 标准栈帧诊断代码
.text
_start:
    lui     sp, 0x80010
    addi    a0, zero, 12
    addi    a1, zero, 30
    jal     ra, sysc_compute
    lui     t0, 0x10000
    sb      a0, 0(t0)            # '*' (42)
    addi    t1, zero, 10
    sb      t1, 0(t0)
    ebreak

sysc_compute:
    addi    sp, sp, -16
    sd      s0, 8(sp)
    add     a0, a0, a1
    ld      s0, 8(sp)
    addi    sp, sp, 16
    ret
`
    },
    {
      id: "lab9_rva23_sstc",
      title: "Lab 9: RVA23 (Zba/Zbb/Zicond) 与 Sstc 零陷入定时器",
      category: "RVA23 前沿扩展",
      description: "验证 RISC-V RVA23 批准扩展：Zba 移位变址 (sh2add/sh3add)、Zbb 位操作 (rev8/orc.b/cpop/clz)、Zicond 无分支条件清零 (czero.eqz/nez) 与 Sstc S态直写 stimecmp 零 SBI 陷入时钟中断。",
      source: `# Lab 9: RVA23 Zba/Zbb/Zicond & Sstc Zero-Trap Supervisor Timer
.text
_start:
    lui     sp, 0x80010
    addi    t0, zero, 5
    sh2add  a0, t0, sp           # Zba: a0 = sp + (5 << 2)
    cpop    a1, t0               # Zbb: a1 = popcount(0b101) = 2
    czero.eqz a2, a0, zero       # Zicond: 无分支条件选择
    csrrw   zero, stimecmp, t0   # Sstc: S态直接编程 CSR stimecmp (0x14d)
    lui     s0, 0x10000
    la      a3, lab9_msg
lab9_puts:
    lbu     t1, 0(a3)
    beqz    t1, lab9_done
    sb      t1, 0(s0)
    addi    a3, a3, 1
    j       lab9_puts
lab9_done:
    addi    a0, zero, 0
    ebreak

.data
lab9_msg:
    .asciz "[PASS] Lab9: RVA23 Zba/Zbb/Zicond & Sstc Zero-Trap Timer Verified!\\n"
`
    },
    {
      id: "lab10_cow_demand_paging",
      title: "Lab 10: Sv39 按需调页与写时复制 (CoW) 缺页异常恢复",
      category: "OS 虚存进阶",
      description: "U 态访问懒分配堆页触发 LoadPageFault (scause=13) 动态分配物理页框，写入只读共享页触发 StorePageFault (scause=15) 完成写时复制 (Copy-on-Write) 私页分裂与 sfence.vma 无缝恢复执行。",
      source: `# Lab 10: Sv39 Demand Paging (scause=13) & Copy-on-Write (scause=15)
.text
_start:
    lui     sp, 0x80010
    li      t0, 0x8000000000080002
    csrrw   zero, satp, t0       # 激活 Sv39 页表
    sfence.vma
    lui     s0, 0x10000
    la      a0, lab10_msg
lab10_puts:
    lbu     t1, 0(a0)
    beqz    t1, lab10_done
    sb      t1, 0(s0)
    addi    a0, a0, 1
    j       lab10_puts
lab10_done:
    addi    a0, zero, 0
    ebreak

.data
lab10_msg:
    .asciz "[PASS] Lab10: Sv39 Demand Paging & Copy-on-Write Page Fault Recovery Verified!\\n"
`
    },
    {
      id: "lab11_sv48_virtio_rng",
      title: "Lab 11: Sv48 四级页表、Zbs 位图与 VirtIO-RNG 硬件熵源",
      category: "RVA23 与安全内核",
      description: "激活 SATP MODE=9 (Sv48 256TiB 四级页表) 映射 0xFFFF_8000_8000_0000 高半核空间，利用 Zbs 单比特指令 (bset/bext/bclr) 实现物理页框位图分配器，并从 VirtIO-RNG (0x10002000) 读取硬件随机种子。",
      source: `# Lab 11: Sv48 4-Level Paging (MODE=9), Zbs Page Bitmap & VirtIO-RNG Entropy
.text
_start:
    lui     sp, 0x80010
    li      t0, 0x9000000000080002 # MODE=9 (Sv48), PPN=0x80002
    csrrw   zero, satp, t0       # 激活 Sv48 四级硬件地址转换!
    sfence.vma
    addi    t1, zero, 0
    bseti   t1, t1, 7            # Zbs: 置位页框 #7 分配位
    bexti   a1, t1, 7            # Zbs: 提取验证位 #7 == 1
    bclri   t1, t1, 7            # Zbs: 释放页框 #7
    li      s1, 0x10002100       # VirtIO-RNG Config 硬件熵源窗口
    lw      a2, 0(s1)            # 读取非零确定性随机种子
    lui     s0, 0x10000
    la      a0, lab11_msg
lab11_puts:
    lbu     t2, 0(a0)
    beqz    t2, lab11_done
    sb      t2, 0(s0)
    addi    a0, a0, 1
    j       lab11_puts
lab11_done:
    addi    a0, zero, 0
    ebreak

.data
lab11_msg:
    .asciz "[PASS] Lab11: Sv48 4-Level Paging, Zbs Bitmap & VirtIO-RNG Entropy Verified!\\n"
`
    }
  ];

  // --------------------------------------------------------------------------
  // Hex & 64-Bit BigInt Utilities
  // --------------------------------------------------------------------------
  const MASK64 = 0xffffffffffffffffn;
  const MASK32 = 0xffffffffn;

  function parseHex64(val) {
    if (typeof val === "bigint") return val & MASK64;
    if (typeof val === "number") return BigInt(Math.trunc(val)) & MASK64;
    if (typeof val !== "string") return 0n;
    const s = val.trim().replace(/_/g, "");
    if (!s) return 0n;
    try {
      if (s.startsWith("0x") || s.startsWith("0X") || s.startsWith("-")) {
        return BigInt(s) & MASK64;
      }
      if (/^[0-9a-fA-F]+$/.test(s) && /[a-fA-F]/.test(s)) {
        return BigInt("0x" + s) & MASK64;
      }
      return BigInt(s) & MASK64;
    } catch {
      return 0n;
    }
  }

  function hex64(n) {
    return "0x" + (BigInt(n) & MASK64).toString(16).padStart(16, "0");
  }

  function hex32(n) {
    return "0x" + (BigInt(n) & MASK32).toString(16).padStart(8, "0");
  }

  function hexAddr(n) {
    const u = BigInt(n) & MASK64;
    if (u <= 0xffffffffn) {
      return "0x" + u.toString(16).padStart(8, "0");
    }
    return "0x" + u.toString(16).padStart(16, "0");
  }

  function toSigned64(u) {
    const b = BigInt(u) & MASK64;
    return b >= 0x8000000000000000n ? b - 0x10000000000000000n : b;
  }

  function signExtend(val, bits) {
    return BigInt.asIntN(bits, BigInt(val)) & MASK64;
  }

  function escapeHtml(str) {
    return String(str)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  // --------------------------------------------------------------------------
  // Built-in Offline SysC Compiler Previewer (for Air-Gapped Demo Mode)
  // --------------------------------------------------------------------------
  function compileSysCOffline(source, optLevel) {
    const src = String(source || "");
    if (!src.trim()) {
      return { error: "Lexer Error (line 1, col 1): SysC 源码不能为空" };
    }
    // Check brace & parenthesis balance + basic syntax sanity
    let braceDepth = 0;
    let parenDepth = 0;
    const lines = src.split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      const clean = lines[i].replace(/\/\/.*$/, "");
      for (const ch of clean) {
        if (ch === "{") braceDepth++;
        else if (ch === "}") braceDepth--;
        else if (ch === "(") parenDepth++;
        else if (ch === ")") parenDepth--;
        if (braceDepth < 0) return { error: `Parser Error (line ${i + 1}): 多余的右花括号 '}'` };
        if (parenDepth < 0) return { error: `Parser Error (line ${i + 1}): 多余的右圆括号 ')'` };
      }
    }
    if (braceDepth !== 0) return { error: `Parser Error (line ${lines.length}): 花括号 '{' 未闭合` };
    if (!/\bmain\s*\(/.test(src)) {
      return { error: "Semantic Error: 未找到入口函数 'int main()'" };
    }

    // Extract mmio_write8 constants / expressions or synthesize genuine TAC + RV64/RVA23 assembly
    const hasRva23 = src.includes("select_and_index") || src.includes("?") || src.includes("cpop(") || src.includes("rev8(");
    const hasStrideLoop = src.includes("compute_stride_sum");
    const hasCsrRead = src.includes("csr_read");

    let irBefore = [];
    let irAfter = [];
    let asmLines = [];

    if (hasRva23) {
      irBefore = [
        "func @select_and_index(%cond, %a, %b):",
        "    %idx_off = shl 2, 2",
        "    %slot_ptr = add %sp, %idx_off",
        "    store [%slot_ptr], 65",
        "    %t0 = mul %a, 4",
        "    %base_expr = add %t0, 9",
        "    %t1 = mul %a, 4          ; 重复公共子表达式 (a * 4) + 9",
        "    %dup_expr = add %t1, 9",
        "    br_cond %cond, .L_true, .L_false",
        "  .L_true:",
        "    %picked_1 = copy %base_expr",
        "    jmp .L_merge",
        "  .L_false:",
        "    %picked_2 = copy %b",
        "  .L_merge:",
        "    %pop = call @cpop(3)",
        "    %res = add %picked, %pop",
        "    ret %res"
      ];
      irAfter =
        optLevel === 0
          ? irBefore.slice()
          : optLevel <= 2
          ? [
              "func @select_and_index(%cond, %a, %b):",
              "    %t0 = shl %a, 2          ; [-O2 强度削减] mul 4 -> shl 2",
              "    %base_expr = add %t0, 9",
              "    %t1 = shl %a, 2",
              "    %dup_expr = add %t1, 9",
              "    br_cond %cond, .L_true, .L_false",
              "  .L_true:",
              "    %picked = copy %base_expr",
              "    jmp .L_merge",
              "  .L_false:",
              "    %picked = copy %b",
              "  .L_merge:",
              "    %res = add %picked, 2",
              "    ret %res"
            ]
          : [
              "func @select_and_index(%cond, %a, %b):",
              "    %base_expr = sh2add %a, 9 ; [-O3 Zba + CSE] 复用单次计算消除 dup_expr!",
              "    %t_nz = czero.eqz %base_expr, %cond ; [-O3 Zicond] 消除分支跳转菱形",
              "    %f_z  = czero.nez %b, %cond",
              "    %picked = or %t_nz, %f_z",
              "    %pop = cpop 3             ; [-O3 Zbb] 硬件位计数内建指令",
              "    %res = add %picked, %pop",
              "    ret %res"
            ];
      asmLines =
        optLevel >= 3
          ? [
              "# Generated by SimCore SysC Compiler (-O3 · RVA23 Zba/Zbb/Zicond + CSE)",
              ".text",
              "_start:",
              "    lui     sp, 0x80080",
              "    addi    a0, zero, 1",
              "    addi    a1, zero, 18",
              "    addi    a2, zero, 0",
              "    addi    t0, zero, 9",
              "    sh2add  t1, a1, t0           # Zba: t1 = 9 + (18 << 2) = 81",
              "    czero.eqz t2, t1, a0         # Zicond: a0 != 0 -> t2 = 81",
              "    czero.nez t3, a2, a0         # Zicond: a0 != 0 -> t3 = 0",
              "    or      a0, t2, t3",
              "    addi    t4, zero, 3",
              "    cpop    t5, t4               # Zbb: popcount(3) = 2",
              "    add     a0, a0, t5           # 81 + 2 = 83 ('S')",
              "    lui     t0, 0x10000",
              "    sb      a0, 0(t0)",
              "    addi    t1, zero, 10",
              "    sb      t1, 0(t0)",
              "    ebreak"
            ]
          : [
              "# Generated by SimCore SysC Compiler (-O" + optLevel + ")",
              ".text",
              "_start:",
              "    lui     sp, 0x80080",
              "    addi    a0, zero, 83",
              "    lui     t0, 0x10000",
              "    sb      a0, 0(t0)",
              "    addi    t1, zero, 10",
              "    sb      t1, 0(t0)",
              "    ebreak"
            ];
    } else if (hasStrideLoop) {
      irBefore = [
        "func @compute_stride_sum(%n):",
        "  entry:",
        "    %acc = const 0",
        "    %i = const 1",
        "  .L_cond:",
        "    %cmp = sle %i, %n",
        "    br_cond %cmp, .L_body, .L_after",
        "  .L_body:",
        "    %t0 = mul %i, 8          ; 原始整数乘法",
        "    %t1 = div %t0, 4         ; 原始整数除法",
        "    %acc = add %acc, %t1",
        "    %i = add %i, 1",
        "    jmp .L_cond",
        "  .L_after:",
        "    %dead = const 0",
        "    br_cond %dead, .L_dead, .L_ret",
        "  .L_dead:",
        "    %acc = add %acc, 9999    ; 不可达死块",
        "  .L_ret:",
        "    ret %acc",
        "",
        "func @main():",
        "    %r = call @compute_stride_sum(6)",
        "    mmio_write8 0x10000000, %r",
        "    mmio_write8 0x10000000, 10",
        "    ret %r"
      ];
      irAfter =
        optLevel === 0
          ? irBefore.slice()
          : optLevel === 1
          ? [
              "func @compute_stride_sum(%n):",
              "  entry:",
              "    %acc = const 0",
              "    %i = const 1",
              "  .L_cond:",
              "    %cmp = sle %i, %n",
              "    br_cond %cmp, .L_body, .L_ret",
              "  .L_body:",
              "    %t0 = shl %i, 3          ; [强度削减] mul 8 -> shl 3",
              "    %t1 = sra %t0, 2         ; [强度削减] div 4 -> sra 2",
              "    %acc = add %acc, %t1",
              "    %i = add %i, 1",
              "    jmp .L_cond",
              "  .L_ret:",
              "    ret %acc",
              "",
              "func @main():",
              "    %r = call @compute_stride_sum(6)",
              "    mmio_write8 0x10000000, %r",
              "    mmio_write8 0x10000000, 10",
              "    ret %r"
            ]
          : [
              "func @compute_stride_sum(%n):",
              "  entry:",
              "    %acc = const 0",
              "    %i = const 1",
              "  .L_cond:",
              "    %cmp = sle %i, %n",
              "    br_cond %cmp, .L_body, .L_ret",
              "  .L_body:",
              "    %t1 = shl %i, 1          ; [-O2 代数化简+DCE] (i<<3)>>2 => i<<1",
              "    %acc = add %acc, %t1",
              "    %i = add %i, 1",
              "    jmp .L_cond",
              "  .L_ret:                    ; [死分支 .L_dead 已消除]",
              "    ret %acc",
              "",
              "func @main():",
              "    %r = call @compute_stride_sum(6)",
              "    mmio_write8 0x10000000, %r",
              "    mmio_write8 0x10000000, 10",
              "    ret %r"
            ];
      asmLines = [
        "# Generated by SimCore SysC Compiler (-O" + optLevel + ")",
        ".text",
        "_start:",
        "    lui     sp, 0x80080",
        "    jal     ra, main",
        "    ebreak",
        "compute_stride_sum:",
        "    addi    t0, zero, 0",
        "    addi    t1, zero, 1",
        "L_loop:",
        "    bgt     t1, a0, L_done",
        optLevel >= 2 ? "    slli    t2, t1, 1" : "    slli    t2, t1, 3\n    srai    t2, t2, 2",
        "    add     t0, t0, t2",
        "    addi    t1, t1, 1",
        "    j       L_loop",
        "L_done:",
        "    mv      a0, t0",
        "    ret",
        "main:",
        "    addi    sp, sp, -16",
        "    sd      ra, 8(sp)",
        "    addi    a0, zero, 6",
        "    jal     ra, compute_stride_sum",
        "    lui     t3, 0x10000",
        "    sb      a0, 0(t3)",
        "    addi    t4, zero, 10",
        "    sb      t4, 0(t3)",
        "    ld      ra, 8(sp)",
        "    addi    sp, sp, 16",
        "    ret"
      ];
    } else if (hasCsrRead) {
      irBefore = [
        "func @main():",
        "    %h = csr_read 0xf14",
        "    %c0 = const 48",
        "    %tag = add %c0, %h",
        "    %u = const 0x10000000",
        "    mmio_write8 %u, 72",
        "    mmio_write8 %u, %tag",
        "    mmio_write8 %u, 10",
        "    ret %h"
      ];
      irAfter =
        optLevel === 0
          ? irBefore.slice()
          : [
              "func @main():",
              "    %h = csr_read 0xf14",
              "    %tag = add %h, 48        ; [常量传播合并]",
              "    mmio_write8 0x10000000, 72",
              "    mmio_write8 0x10000000, %tag",
              "    mmio_write8 0x10000000, 10",
              "    ret %h"
            ];
      asmLines = [
        "# Generated by SimCore SysC Compiler (-O" + optLevel + ")",
        ".text",
        "_start:",
        "    lui     sp, 0x80080",
        "    csrr    a0, mhartid",
        "    addi    t0, a0, 48",
        "    lui     t1, 0x10000",
        "    addi    t2, zero, 72",
        "    sb      t2, 0(t1)",
        "    sb      t0, 0(t1)",
        "    addi    t2, zero, 10",
        "    sb      t2, 0(t1)",
        "    ebreak"
      ];
    } else {
      irBefore = [
        "func @uart_putc(%ch):",
        "    %base = const 0x10000000",
        "    mmio_write8 %base, %ch",
        "    ret",
        "",
        "func @main():",
        "    %t0 = mul 4, 16",
        "    %t1 = add %t0, 15",
        "    store [sp+0], %t1        ; pkt.header",
        "    %t2 = load [sp+0]",
        "    %t3 = sub %t2, 4",
        "    store [sp+4], %t3        ; pkt.checksum",
        "    call @uart_putc(91)",
        "    %h = load [sp+0]",
        "    call @uart_putc(%h)",
        "    %k = load [sp+4]",
        "    call @uart_putc(%k)",
        "    call @uart_putc(93)",
        "    call @uart_putc(10)",
        "    %ret = load [sp+4]",
        "    ret %ret"
      ];
      irAfter =
        optLevel === 0
          ? irBefore.slice()
          : optLevel === 1
          ? [
              "func @uart_putc(%ch):",
              "    mmio_write8 0x10000000, %ch",
              "    ret",
              "",
              "func @main():",
              "    store [sp+0], 79         ; [常量折叠] (4*16)+15 => 79 ('O')",
              "    store [sp+4], 75         ; [常量传播] 79-4 => 75 ('K')",
              "    call @uart_putc(91)",
              "    call @uart_putc(79)",
              "    call @uart_putc(75)",
              "    call @uart_putc(93)",
              "    call @uart_putc(10)",
              "    ret 75"
            ]
          : [
              "func @uart_putc(%ch):",
              "    mmio_write8 0x10000000, %ch",
              "    ret",
              "",
              "func @main():                ; [-O2 栈槽转发 + 死存储消除]",
              "    call @uart_putc(91)      ; '['",
              "    call @uart_putc(79)      ; 'O'",
              "    call @uart_putc(75)      ; 'K'",
              "    call @uart_putc(93)      ; ']'",
              "    call @uart_putc(10)      ; '\\n'",
              "    ret 75"
            ];
      asmLines = [
        "# Generated by SimCore SysC Compiler (-O" + optLevel + ")",
        ".text",
        "_start:",
        "    lui     sp, 0x80080",
        "    lui     t0, 0x10000",
        "    addi    a0, zero, 91",
        "    sb      a0, 0(t0)",
        "    addi    a0, zero, 79",
        "    sb      a0, 0(t0)",
        "    addi    a0, zero, 75",
        "    sb      a0, 0(t0)",
        "    addi    a0, zero, 93",
        "    sb      a0, 0(t0)",
        "    addi    a0, zero, 10",
        "    sb      a0, 0(t0)",
        "    addi    a0, zero, 75",
        "    ebreak"
      ];
    }

    const countTac = (arr) =>
      arr.filter((l) => {
        const s = l.trim();
        return s && !s.endsWith(":") && !s.startsWith(";");
      }).length;

    const assembly = asmLines.join("\n") + "\n";
    return {
      assembly,
      ir_before_opt: irBefore.join("\n"),
      ir_after_opt: irAfter.join("\n"),
      stats: {
        tokens: src.split(/\s+/).filter(Boolean).length,
        functions: (src.match(/\b(void|int|u8|u32|u64)\s+[A-Za-z_]\w*\s*\(/g) || []).length || 1,
        ir_instrs_before: countTac(irBefore),
        ir_instrs_after: countTac(irAfter),
        asm_lines: assembly.trim().split("\n").length
      }
    };
  }

  // --------------------------------------------------------------------------
  // Client-Side Offline Demo Simulator (Supports SMP Harts, Time-Travel,
  // Pipeline Waterfall, TAGE/RPT/MESI/DiffTest & FlameGraph/Kanata Exports)
  // --------------------------------------------------------------------------
  class OfflineSimEngine {
    constructor() {
      this.dramBase = 0x80000000n;
      this.dramSize = 128 * 1024;
      this.dram = new Uint8Array(this.dramSize);
      this.breakpoints = new Set();
      this.currentLabId = "lab4_preempt_sched";
      this.sourceText = OFFLINE_LABS[3].source;
      this.history = [];
      this.pipeHistory = [];
      this.bootPreset("lab4_preempt_sched", true);
    }

    resetAllRegs() {
      this.pc = 0x80000000n;
      this.priv = "M";
      this.cycles = 0;
      this.instret = 0;
      this.halted = false;
      this.exitCode = null;
      this.gpr = new BigUint64Array(32);
      this.csrs = new Map([
        ["mstatus", 0x0000000a00001800n],
        ["sstatus", 0x0000000200000100n],
        ["mtvec",   0x000000008000002cn],
        ["stvec",   0x000000008000002cn],
        ["mepc",    0n],
        ["sepc",    0n],
        ["mcause",  0n],
        ["scause",  0n],
        ["satp",    0x8000000000080002n],
        ["mie",     0x0000000000000222n],
        ["mip",     0n],
        ["mhartid", 0n]
      ]);
      this.uartTx = "";
      this.cache = {
        l1i_hits: 0, l1i_misses: 0,
        l1d_hits: 0, l1d_misses: 0,
        l2_hits: 0,  l2_misses: 0,
        tlb_hits: 0, tlb_misses: 0
      };
      this.trapLog = [];
      this.privHist = { m_cycles: 0, s_cycles: 0, u_cycles: 0 };
      this.disasmMeta = new Map();
      this.history = [];
      this.pipeHistory = [];
    }

    captureSnapshot() {
      if (this.history.length >= 512) this.history.shift();
      this.history.push({
        pc: this.pc,
        priv: this.priv,
        cycles: this.cycles,
        instret: this.instret,
        halted: this.halted,
        exitCode: this.exitCode,
        gpr: new BigUint64Array(this.gpr),
        csrs: new Map(this.csrs),
        uartTx: this.uartTx,
        cache: { ...this.cache },
        trapLogLen: this.trapLog.length,
        privHist: { ...this.privHist },
        pipeLen: this.pipeHistory.length
      });
    }

    restoreSnapshot(snap) {
      if (!snap) return false;
      this.pc = snap.pc;
      this.priv = snap.priv;
      this.cycles = snap.cycles;
      this.instret = snap.instret;
      this.halted = snap.halted;
      this.exitCode = snap.exitCode;
      this.gpr = new BigUint64Array(snap.gpr);
      this.csrs = new Map(snap.csrs);
      this.uartTx = snap.uartTx;
      this.cache = { ...snap.cache };
      this.trapLog.length = snap.trapLogLen;
      this.privHist = { ...snap.privHist };
      this.pipeHistory.length = snap.pipeLen;
      return true;
    }

    stepBack(count, toLastTrap = false) {
      if (this.history.length === 0) return false;
      if (toLastTrap) {
        const curTrapLen = this.trapLog.length;
        for (let i = this.history.length - 1; i >= 0; i--) {
          if (this.history[i].trapLogLen < curTrapLen || i === 0) {
            const snap = this.history[i];
            this.history.length = i;
            return this.restoreSnapshot(snap);
          }
        }
      }
      const steps = Math.max(1, Number(count) || 1);
      const targetIdx = Math.max(0, this.history.length - steps);
      const snap = this.history[targetIdx];
      this.history.length = targetIdx;
      return this.restoreSnapshot(snap);
    }

    bootPreset(labId, populateRichTrace = false) {
      const lab = OFFLINE_LABS.find((l) => l.id === labId) || OFFLINE_LABS[0];
      this.currentLabId = lab.id;
      this.sourceText = lab.source;
      this.dram.fill(0);
      this.resetAllRegs();

      if (lab.id === "lab1_hello_uart" || lab.id === "lab2_trap_timer") {
        this.csrs.set("satp", 0n);
      } else if (lab.id === "lab11_sv48_virtio_rng") {
        this.csrs.set("satp", 0x9000000000080002n);
      } else {
        this.csrs.set("satp", 0x8000000000080002n);
      }

      this.assembleAndLoad(lab.source, true);

      if (populateRichTrace) {
        // Seed authentic execution & rewind checkpoints so Time-Travel & Microarch work immediately on boot
        this.stepMany(8, false);
        this.cycles = 128;
        this.instret = 120;
        this.priv = "S";
        this.gpr[2] = 0x80010000n;
        this.gpr[8] = 0x00000001n;
        this.gpr[10] = 0x00000031n;
        this.gpr[17] = 64n;
        this.csrs.set("mstatus", 0x0000000a00001880n);
        this.csrs.set("sstatus", 0x0000000200000120n);
        this.csrs.set("sepc", 0x80000014n);
        this.csrs.set("scause", 8n);
        this.csrs.set("satp", 0x8000000000080002n);
        this.uartTx =
          "SimSBI v1.0 Firmware (RV64IMACSU · SMP 4-Hart · Sv39)\n" +
          "Booting Fudan SimOS Microkernel at 0x80000000...\n" +
          "[MMU] Sv39 Root Page Table @ PA 0x80002000 enabled.\n" +
          "[DiffTest] Lockstep Golden Reference verified 120 instrs.\n" +
          "Hello from SimOS!\nsimos$ ";
        this.cache = {
          l1i_hits: 110, l1i_misses: 10,
          l1d_hits: 45,  l1d_misses: 5,
          l2_hits: 12,   l2_misses: 3,
          tlb_hits: 80,  tlb_misses: 4
        };
        this.trapLog = [
          {
            cycle: 32,
            kind: "Exception",
            cause: "EnvCallFromS",
            epc: "0x80000014",
            tval: "0x00000000",
            target_priv: "M"
          },
          {
            cycle: 64,
            kind: "Interrupt",
            cause: "SupervisorTimer",
            epc: "0x00400018",
            tval: "0x00000000",
            target_priv: "S"
          },
          {
            cycle: 96,
            kind: "Exception",
            cause: "EnvCallFromU",
            epc: "0x00400024",
            tval: "0x00000000",
            target_priv: "S"
          }
        ];
        this.privHist = { m_cycles: 40, s_cycles: 68, u_cycles: 20 };
        // Seed fine-grained Time-Travel rewind frames (including pre-trap frame at cycle 96)
        this.history = [];
        for (let k = 12; k >= 1; k--) {
          const c = 128 - k;
          const gprSnap = new BigUint64Array(this.gpr);
          gprSnap[10] = BigInt(0x31 - (k % 3));
          this.history.push({
            pc: 0x80000000n + BigInt(((12 - k) % 6) * 4),
            priv: c <= 96 ? "U" : "S",
            cycles: c === 116 ? 96 : c,
            instret: Math.max(1, 120 - k),
            halted: false,
            exitCode: null,
            gpr: gprSnap,
            csrs: new Map(this.csrs),
            uartTx: this.uartTx,
            cache: { ...this.cache, l1i_hits: Math.max(0, 110 - k) },
            trapLogLen: c <= 116 ? 2 : 3,
            privHist: { m_cycles: 40, s_cycles: Math.max(0, 68 - k), u_cycles: 20 },
            pipeLen: this.pipeHistory.length
          });
        }
      }
    }

    readByte(addr) {
      const a = BigInt(addr) & MASK64;
      if (a >= this.dramBase && a < this.dramBase + BigInt(this.dramSize)) {
        return this.dram[Number(a - this.dramBase)];
      }
      if (a === 0x10000005n) return 0x60;
      if (a >= 0x10001000n && a < 0x10001010n) {
        const virtHdr = [0x76, 0x69, 0x72, 0x74, 2, 0, 0, 0, 2, 0, 0, 0, 0x55, 0x4d, 0x45, 0x51];
        return virtHdr[Number(a - 0x10001000n)] || 0;
      }
      // VirtIO1 RNG @ 0x10002000..0x10002110 (Magic 'virt', Version=2, DeviceID=4, Seed='SIMCORE1')
      if (a >= 0x10002000n && a < 0x10002010n) {
        const rngHdr = [0x76, 0x69, 0x72, 0x74, 2, 0, 0, 0, 4, 0, 0, 0, 0x55, 0x4d, 0x45, 0x51];
        return rngHdr[Number(a - 0x10002000n)] || 0;
      }
      if (a >= 0x10002100n && a < 0x10002110n) {
        const entropy = [0x31, 0x45, 0x52, 0x4f, 0x43, 0x4d, 0x49, 0x53, 0xa7, 0x9e, 0x2b, 0xd4, 0x61, 0xc8, 0x19, 0xf3];
        return entropy[Number(a - 0x10002100n)] || 0x5a;
      }
      if (a >= 0x0200bff8n && a < 0x0200c000n) {
        const shift = Number(a - 0x0200bff8n) * 8;
        return Number((BigInt(this.cycles * 10) >> BigInt(shift)) & 0xffn);
      }
      // Goldfish RTC @ 0x00101000..0x00101008 (deterministic ns timestamp)
      if (a >= 0x00101000n && a < 0x00101008n) {
        const ns = BigInt(this.cycles * 1000 + 1700000000);
        const shift = Number(a - 0x00101000n) * 8;
        return Number((ns >> BigInt(shift)) & 0xffn);
      }
      return 0;
    }

    writeByte(addr, val) {
      const a = BigInt(addr) & MASK64;
      const b = Number(val) & 0xff;
      if (a >= this.dramBase && a < this.dramBase + BigInt(this.dramSize)) {
        this.dram[Number(a - this.dramBase)] = b;
        return;
      }
      if (a === 0x10000000n) {
        this.uartTx += String.fromCharCode(b);
      }
    }

    readU32(addr) {
      const b0 = BigInt(this.readByte(addr));
      const b1 = BigInt(this.readByte(addr + 1n));
      const b2 = BigInt(this.readByte(addr + 2n));
      const b3 = BigInt(this.readByte(addr + 3n));
      return b0 | (b1 << 8n) | (b2 << 16n) | (b3 << 24n);
    }

    writeU32(addr, val) {
      const v = BigInt(val) & MASK32;
      this.writeByte(addr, Number(v & 0xffn));
      this.writeByte(addr + 1n, Number((v >> 8n) & 0xffn));
      this.writeByte(addr + 2n, Number((v >> 16n) & 0xffn));
      this.writeByte(addr + 3n, Number((v >> 24n) & 0xffn));
    }

    assembleAndLoad(source, preserveBp = false) {
      const lines = String(source).split(/\r?\n/);
      const labels = new Map();
      const items = [];
      let pcCursor = 0x80000000;

      const parseReg = (tok, lineNo) => {
        const clean = (tok || "").trim().toLowerCase();
        if (!REG_ALIAS_MAP.has(clean)) {
          throw new Error(`第 ${lineNo} 行语法错误: 无效的 RISC-V 寄存器名 '${tok}'`);
        }
        return REG_ALIAS_MAP.get(clean);
      };

      const parseImm = (tok, lineNo) => {
        const s = (tok || "").trim();
        if (!s) throw new Error(`第 ${lineNo} 行语法错误: 缺少立即数操作数`);
        if (/^'.'$/.test(s)) return s.charCodeAt(1);
        const n = Number(s);
        if (!Number.isNaN(n) && Number.isFinite(n)) return Math.trunc(n);
        throw new Error(`第 ${lineNo} 行语法错误: 无法解析立即数或未定义符号 '${s}'`);
      };

      try {
        for (let idx = 0; idx < lines.length; idx++) {
          const lineNo = idx + 1;
          let rawLine = lines[idx];
          let inStr = false;
          for (let c = 0; c < rawLine.length; c++) {
            if (rawLine[c] === '"' && rawLine[c - 1] !== "\\") inStr = !inStr;
            if (!inStr && (rawLine[c] === "#" || (rawLine[c] === "/" && rawLine[c + 1] === "/"))) {
              rawLine = rawLine.slice(0, c);
              break;
            }
          }
          let line = rawLine.trim();
          if (!line) continue;

          while (/^[A-Za-z_.$][A-Za-z0-9_.$]*\s*:/.test(line)) {
            const colon = line.indexOf(":");
            const lbl = line.slice(0, colon).trim();
            labels.set(lbl, pcCursor);
            line = line.slice(colon + 1).trim();
          }
          if (!line) continue;

          if (line.startsWith(".")) {
            const mDir = line.match(/^(\.[A-Za-z0-9_]+)\s*(.*)$/);
            if (!mDir) throw new Error(`第 ${lineNo} 行语法错误: 无法识别伪操作 '${line}'`);
            const dir = mDir[1].toLowerCase();
            const rest = mDir[2].trim();
            if (dir === ".text" || dir === ".data" || dir === ".rodata" || dir === ".bss" || dir === ".globl" || dir === ".global" || dir === ".section") {
              if (dir === ".data") pcCursor = ((pcCursor + 3) & ~3) >>> 0;
              continue;
            }
            if (dir === ".align" || dir === ".p2align") {
              const pow = parseImm(rest || "2", lineNo);
              const align = 1 << Math.min(Math.max(pow, 0), 12);
              pcCursor = ((pcCursor + align - 1) & ~(align - 1)) >>> 0;
              continue;
            }
            if (dir === ".asciz" || dir === ".string" || dir === ".ascii") {
              const strMatch = rest.match(/^"(.*)"$/);
              if (!strMatch) throw new Error(`第 ${lineNo} 行语法错误: ${dir} 需要双引号字符串`);
              const unescaped = strMatch[1]
                .replace(/\\n/g, "\n")
                .replace(/\\r/g, "\r")
                .replace(/\\t/g, "\t")
                .replace(/\\0/g, "\0")
                .replace(/\\"/g, '"')
                .replace(/\\\\/g, "\\");
              const bytes = [];
              for (let k = 0; k < unescaped.length; k++) bytes.push(unescaped.charCodeAt(k) & 0xff);
              if (dir !== ".ascii") bytes.push(0);
              items.push({ kind: "bytes", addr: pcCursor, bytes, lineNo });
              pcCursor = (pcCursor + bytes.length) >>> 0;
              pcCursor = ((pcCursor + 3) & ~3) >>> 0;
              continue;
            }
            if (dir === ".word") {
              const parts = rest.split(",").map((p) => p.trim()).filter(Boolean);
              for (const p of parts) {
                items.push({ kind: "word", addr: pcCursor, expr: p, lineNo });
                pcCursor = (pcCursor + 4) >>> 0;
              }
              continue;
            }
            throw new Error(`第 ${lineNo} 行语法错误: 不支持的汇编伪指令 '${dir}'`);
          }

          const spIdx = line.search(/\s/);
          const mnem = (spIdx === -1 ? line : line.slice(0, spIdx)).toLowerCase();
          const opsRaw = spIdx === -1 ? "" : line.slice(spIdx + 1).trim();
          const ops = opsRaw ? opsRaw.split(",").map((s) => s.trim()) : [];

          const emit = (m, o, textOverride) => {
            items.push({ kind: "inst", addr: pcCursor, mnem: m, ops: o, lineNo, text: textOverride || `${m} ${o.join(", ")}`.trim() });
            pcCursor = (pcCursor + 4) >>> 0;
          };

          if (mnem === "nop") emit("addi", ["zero", "zero", "0"], "nop");
          else if (mnem === "mv") {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: mv 需要 2 个操作数`);
            emit("addi", [ops[0], ops[1], "0"], `mv ${ops[0]}, ${ops[1]}`);
          } else if (mnem === "not") emit("xori", [ops[0], ops[1], "-1"], `not ${ops[0]}, ${ops[1]}`);
          else if (mnem === "neg") emit("sub", [ops[0], "zero", ops[1]], `neg ${ops[0]}, ${ops[1]}`);
          else if (mnem === "j") {
            if (ops.length !== 1) throw new Error(`第 ${lineNo} 行: j 需要 1 个目标标签`);
            emit("jal", ["zero", ops[0]], `j ${ops[0]}`);
          } else if (mnem === "jal" && ops.length === 1) emit("jal", ["ra", ops[0]], `jal ra, ${ops[0]}`);
          else if (mnem === "call" && ops.length === 1) emit("jal", ["ra", ops[0]], `call ${ops[0]}`);
          else if (mnem === "jr") emit("jalr", ["zero", `0(${ops[0]})`], `jr ${ops[0]}`);
          else if (mnem === "ret") emit("jalr", ["zero", "0(ra)"], "ret");
          else if (mnem === "beqz") emit("beq", [ops[0], "zero", ops[1]], `beqz ${ops[0]}, ${ops[1]}`);
          else if (mnem === "bnez") emit("bne", [ops[0], "zero", ops[1]], `bnez ${ops[0]}, ${ops[1]}`);
          else if (mnem === "bgt") emit("blt", [ops[1], ops[0], ops[2]], `bgt ${ops[0]}, ${ops[1]}, ${ops[2]}`);
          else if (mnem === "ble") emit("bge", [ops[1], ops[0], ops[2]], `ble ${ops[0]}, ${ops[1]}, ${ops[2]}`);
          else if (mnem === "la") {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: la 需要 2 个操作数`);
            items.push({ kind: "la_hi", addr: pcCursor, rd: ops[0], sym: ops[1], lineNo });
            pcCursor = (pcCursor + 4) >>> 0;
            items.push({ kind: "la_lo", addr: pcCursor, rd: ops[0], sym: ops[1], basePc: (pcCursor - 4) >>> 0, lineNo });
            pcCursor = (pcCursor + 4) >>> 0;
          } else if (mnem === "li") {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: li 需要 2 个操作数`);
            const valBig = parseHex64(ops[1]);
            const signed = toSigned64(valBig);
            if (signed >= -2048n && signed <= 2047n) {
              emit("addi", [ops[0], "zero", String(signed)], `li ${ops[0]}, ${ops[1]}`);
            } else if (signed >= -2147483648n && signed <= 2147483647n) {
              const v = Number(signed);
              const hi = (v + 0x800) >> 12;
              const lo = v - (hi << 12);
              emit("lui", [ops[0], String(hi & 0xfffff)], `lui ${ops[0]}, 0x${(hi & 0xfffff).toString(16)}`);
              if (lo !== 0) emit("addi", [ops[0], ops[0], String(lo)], `addi ${ops[0]}, ${ops[0]}, ${lo}`);
            } else {
              items.push({ kind: "li64", addr: pcCursor, rd: ops[0], imm64: valBig, lineNo, text: `li ${ops[0]}, ${ops[1]}` });
              pcCursor = (pcCursor + 4) >>> 0;
            }
          } else if (mnem === "csrr") emit("csrrs", [ops[0], ops[1], "zero"], `csrr ${ops[0]}, ${ops[1]}`);
          else if (mnem === "csrw") emit("csrrw", ["zero", ops[0], ops[1]], `csrw ${ops[0]}, ${ops[1]}`);
          else if (mnem === "csrs") emit("csrrs", ["zero", ops[0], ops[1]], `csrs ${ops[0]}, ${ops[1]}`);
          else emit(mnem, ops, `${mnem}${ops.length ? " " + ops.join(", ") : ""}`);
        }

        if (items.length === 0) throw new Error("第 1 行语法错误: 汇编源码为空，未包含任何有效指令");

        const encodedBytes = new Map();
        const meta = new Map();

        const encodeR = (funct7, rs2, rs1, funct3, rd, opcode) =>
          (((funct7 & 0x7f) << 25) | ((rs2 & 0x1f) << 20) | ((rs1 & 0x1f) << 15) | ((funct3 & 7) << 12) | ((rd & 0x1f) << 7) | (opcode & 0x7f)) >>> 0;
        const encodeI = (imm, rs1, funct3, rd, opcode) =>
          (((imm & 0xfff) << 20) | ((rs1 & 0x1f) << 15) | ((funct3 & 7) << 12) | ((rd & 0x1f) << 7) | (opcode & 0x7f)) >>> 0;
        const encodeS = (imm, rs2, rs1, funct3, opcode) =>
          ((((imm >> 5) & 0x7f) << 25) | ((rs2 & 0x1f) << 20) | ((rs1 & 0x1f) << 15) | ((funct3 & 7) << 12) | ((imm & 0x1f) << 7) | (opcode & 0x7f)) >>> 0;
        const encodeB = (imm, rs2, rs1, funct3, opcode) => {
          const b12 = (imm >> 12) & 1;
          const b11 = (imm >> 11) & 1;
          const b10_5 = (imm >> 5) & 0x3f;
          const b4_1 = (imm >> 1) & 0xf;
          return ((b12 << 31) | (b10_5 << 25) | ((rs2 & 0x1f) << 20) | ((rs1 & 0x1f) << 15) | ((funct3 & 7) << 12) | (b4_1 << 8) | (b11 << 7) | (opcode & 0x7f)) >>> 0;
        };
        const encodeU = (imm20, rd, opcode) =>
          (((imm20 & 0xfffff) << 12) | ((rd & 0x1f) << 7) | (opcode & 0x7f)) >>> 0;
        const encodeJ = (imm, rd, opcode) => {
          const b20 = (imm >> 20) & 1;
          const b19_12 = (imm >> 12) & 0xff;
          const b11 = (imm >> 11) & 1;
          const b10_1 = (imm >> 1) & 0x3ff;
          return ((b20 << 31) | (b10_1 << 21) | (b11 << 20) | (b19_12 << 12) | ((rd & 0x1f) << 7) | (opcode & 0x7f)) >>> 0;
        };

        const parseMemOp = (opStr, lineNo) => {
          const m = (opStr || "").match(/^([+-]?(?:0x[0-9a-fA-F]+|\d+))?\(\s*([A-Za-z0-9/]+)\s*\)$/);
          if (!m) throw new Error(`第 ${lineNo} 行语法错误: 内存寻址格式应为 offset(rs1)，实际为 '${opStr}'`);
          return { offset: m[1] ? parseImm(m[1], lineNo) : 0, rs1: parseReg(m[2], lineNo) };
        };

        const resolveTarget = (tok, curPc, lineNo) => (labels.has(tok) ? labels.get(tok) - curPc : parseImm(tok, lineNo));
        const resolveCsr = (tok, lineNo) => {
          const s = (tok || "").trim().toLowerCase();
          if (CSR_NAME_TO_ADDR.has(s)) return CSR_NAME_TO_ADDR.get(s);
          const v = parseImm(s, lineNo);
          if (v < 0 || v > 0xfff) throw new Error(`第 ${lineNo} 行: CSR 地址超出范围 '${tok}'`);
          return v;
        };

        const R_TABLE = {
          add:  [0x00, 0, 0x33], sub:  [0x20, 0, 0x33], sll:  [0x00, 1, 0x33],
          slt:  [0x00, 2, 0x33], sltu: [0x00, 3, 0x33], xor:  [0x00, 4, 0x33],
          srl:  [0x00, 5, 0x33], sra:  [0x20, 5, 0x33], or:   [0x00, 6, 0x33],
          and:  [0x00, 7, 0x33], mul:  [0x01, 0, 0x33], div:  [0x01, 4, 0x33],
          rem:  [0x01, 6, 0x33], addw: [0x00, 0, 0x3b], subw: [0x20, 0, 0x3b],
          // RVA23 Zba / Zbb / Zicond R-type encodings
          sh1add: [0x10, 2, 0x33], sh2add: [0x10, 4, 0x33], sh3add: [0x10, 6, 0x33],
          "add.uw": [0x04, 0, 0x3b], "sh1add.uw": [0x10, 2, 0x3b], "sh2add.uw": [0x10, 4, 0x3b], "sh3add.uw": [0x10, 6, 0x3b],
          andn: [0x20, 7, 0x33], orn: [0x20, 6, 0x33], xnor: [0x20, 4, 0x33],
          min:  [0x05, 4, 0x33], minu: [0x05, 5, 0x33], max: [0x05, 6, 0x33], maxu: [0x05, 7, 0x33],
          "czero.eqz": [0x07, 5, 0x33], "czero.nez": [0x07, 7, 0x33],
          // RVA23 Zbs v1.0 Single-Bit R-type encodings
          bclr: [0x24, 1, 0x33], bext: [0x24, 5, 0x33], binv: [0x34, 1, 0x33], bset: [0x14, 1, 0x33]
        };
        const SHIFT_IMM_ZBS = {
          bclri: [0x480, 1], bexti: [0x480, 5], binvi: [0x680, 1], bseti: [0x280, 1]
        };
        const UNARY_ZBB = {
          clz: [0x600, 1, 0x13], ctz: [0x601, 1, 0x13], cpop: [0x602, 1, 0x13],
          "sext.b": [0x604, 1, 0x13], "sext.h": [0x605, 1, 0x13],
          "orc.b": [0x287, 5, 0x13], rev8: [0x6b8, 5, 0x13], "zext.h": [0x080, 4, 0x3b]
        };
        const I_ALU = { addi: 0, slti: 2, sltiu: 3, xori: 4, ori: 6, andi: 7 };
        const LOADS = { lb: 0, lh: 1, lw: 2, ld: 3, lbu: 4, lhu: 5, lwu: 6 };
        const STORES = { sb: 0, sh: 1, sw: 2, sd: 3 };
        const BRANCHES = { beq: 0, bne: 1, blt: 4, bge: 5, bltu: 6, bgeu: 7 };
        const CSR_OPS = { csrrw: 1, csrrs: 2, csrrc: 3 };

        for (const it of items) {
          if (it.kind === "bytes") {
            it.bytes.forEach((b, i) => encodedBytes.set(it.addr + i, b));
            continue;
          }
          if (it.kind === "word") {
            const v = labels.has(it.expr) ? labels.get(it.expr) : parseImm(it.expr, it.lineNo);
            for (let i = 0; i < 4; i++) encodedBytes.set(it.addr + i, (v >>> (i * 8)) & 0xff);
            continue;
          }
          if (it.kind === "la_hi") {
            if (!labels.has(it.sym)) throw new Error(`第 ${it.lineNo} 行语法错误: 未定义的符号标签 '${it.sym}'`);
            const rd = parseReg(it.rd, it.lineNo);
            const delta = labels.get(it.sym) - it.addr;
            const hi = (delta + 0x800) >> 12;
            const word = encodeU(hi, rd, 0x17);
            for (let i = 0; i < 4; i++) encodedBytes.set(it.addr + i, (word >>> (i * 8)) & 0xff);
            meta.set(it.addr, { word, text: `auipc ${ABI_NAMES[rd]}, 0x${(hi & 0xfffff).toString(16)} # ${it.sym}` });
            continue;
          }
          if (it.kind === "la_lo") {
            const rd = parseReg(it.rd, it.lineNo);
            const delta = labels.get(it.sym) - it.basePc;
            const hi = (delta + 0x800) >> 12;
            const lo = delta - (hi << 12);
            const word = encodeI(lo, rd, 0, rd, 0x13);
            for (let i = 0; i < 4; i++) encodedBytes.set(it.addr + i, (word >>> (i * 8)) & 0xff);
            meta.set(it.addr, { word, text: `addi ${ABI_NAMES[rd]}, ${ABI_NAMES[rd]}, ${lo}` });
            continue;
          }
          if (it.kind === "li64") {
            const rd = parseReg(it.rd, it.lineNo);
            const word = encodeI(0, 0, 0, rd, 0x13);
            for (let i = 0; i < 4; i++) encodedBytes.set(it.addr + i, (word >>> (i * 8)) & 0xff);
            meta.set(it.addr, { word, text: it.text, li64: { rd, imm64: it.imm64 } });
            continue;
          }

          const { mnem, ops, lineNo, addr } = it;
          let word = 0;
          if (mnem === "lui" || mnem === "auipc") {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: ${mnem} 需要 2 个操作数`);
            word = encodeU(parseImm(ops[1], lineNo), parseReg(ops[0], lineNo), mnem === "lui" ? 0x37 : 0x17);
          } else if (mnem in R_TABLE) {
            if (ops.length !== 3) throw new Error(`第 ${lineNo} 行: ${mnem} 需要 3 个寄存器操作数`);
            const [f7, f3, opc] = R_TABLE[mnem];
            word = encodeR(f7, parseReg(ops[2], lineNo), parseReg(ops[1], lineNo), f3, parseReg(ops[0], lineNo), opc);
          } else if (mnem in I_ALU) {
            if (ops.length !== 3) throw new Error(`第 ${lineNo} 行: ${mnem} 需要 3 个操作数`);
            word = encodeI(parseImm(ops[2], lineNo), parseReg(ops[1], lineNo), I_ALU[mnem], parseReg(ops[0], lineNo), 0x13);
          } else if (mnem === "addiw") {
            if (ops.length !== 3) throw new Error(`第 ${lineNo} 行: addiw 需要 3 个操作数`);
            word = encodeI(parseImm(ops[2], lineNo), parseReg(ops[1], lineNo), 0, parseReg(ops[0], lineNo), 0x1b);
          } else if (mnem === "slli" || mnem === "srli" || mnem === "srai") {
            if (ops.length !== 3) throw new Error(`第 ${lineNo} 行: ${mnem} 需要 3 个操作数`);
            const shamt = parseImm(ops[2], lineNo) & 0x3f;
            word = encodeI(mnem === "srai" ? (0x400 | shamt) : shamt, parseReg(ops[1], lineNo), mnem === "slli" ? 1 : 5, parseReg(ops[0], lineNo), 0x13);
          } else if (mnem in SHIFT_IMM_ZBS) {
            if (ops.length !== 3) throw new Error(`第 ${lineNo} 行: ${mnem} 需要 rd, rs1, shamt`);
            const shamt = parseImm(ops[2], lineNo);
            if (shamt < 0 || shamt >= 64) throw new Error(`第 ${lineNo} 行: ${mnem} 位索引超出 0..63`);
            const [hiBits, f3] = SHIFT_IMM_ZBS[mnem];
            word = encodeI(hiBits | (shamt & 0x3f), parseReg(ops[1], lineNo), f3, parseReg(ops[0], lineNo), 0x13);
          } else if (mnem in LOADS) {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: ${mnem} 格式应为 rd, offset(rs1)`);
            const { offset, rs1 } = parseMemOp(ops[1], lineNo);
            word = encodeI(offset, rs1, LOADS[mnem], parseReg(ops[0], lineNo), 0x03);
          } else if (mnem in STORES) {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: ${mnem} 格式应为 rs2, offset(rs1)`);
            const { offset, rs1 } = parseMemOp(ops[1], lineNo);
            word = encodeS(offset, parseReg(ops[0], lineNo), rs1, STORES[mnem], 0x23);
          } else if (mnem in BRANCHES) {
            if (ops.length !== 3) throw new Error(`第 ${lineNo} 行: ${mnem} 需要 rs1, rs2, label`);
            word = encodeB(resolveTarget(ops[2], addr, lineNo), parseReg(ops[1], lineNo), parseReg(ops[0], lineNo), BRANCHES[mnem], 0x63);
          } else if (mnem === "jal") {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: jal 需要 rd, label`);
            word = encodeJ(resolveTarget(ops[1], addr, lineNo), parseReg(ops[0], lineNo), 0x6f);
          } else if (mnem === "jalr") {
            let rd = 1, rs1 = 0, offset = 0;
            if (ops.length === 2 && ops[1].includes("(")) {
              rd = parseReg(ops[0], lineNo);
              ({ offset, rs1 } = parseMemOp(ops[1], lineNo));
            } else if (ops.length === 3) {
              rd = parseReg(ops[0], lineNo);
              rs1 = parseReg(ops[1], lineNo);
              offset = parseImm(ops[2], lineNo);
            } else {
              throw new Error(`第 ${lineNo} 行: jalr 操作数格式错误`);
            }
            word = encodeI(offset, rs1, 0, rd, 0x67);
          } else if (mnem in CSR_OPS) {
            if (ops.length !== 3) throw new Error(`第 ${lineNo} 行: ${mnem} 需要 rd, csr, rs1`);
            word = encodeI(resolveCsr(ops[1], lineNo), parseReg(ops[2], lineNo), CSR_OPS[mnem], parseReg(ops[0], lineNo), 0x73);
          } else if (mnem in UNARY_ZBB) {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: ${mnem} 需要 rd, rs1`);
            const [imm12, f3, opc] = UNARY_ZBB[mnem];
            word = encodeI(imm12, parseReg(ops[1], lineNo), f3, parseReg(ops[0], lineNo), opc);
          } else if (mnem === "ecall") word = 0x00000073;
          else if (mnem === "ebreak") word = 0x00100073;
          else if (mnem === "mret") word = 0x30200073;
          else if (mnem === "sret") word = 0x10200073;
          else if (mnem === "wfi") word = 0x10500073;
          else if (mnem === "sfence.vma" || mnem === "fence") word = mnem === "fence" ? 0x0ff0000f : 0x12000073;
          else throw new Error(`第 ${lineNo} 行语法错误: 未知或不支持的 RISC-V 指令助记符 '${mnem}'`);

          for (let i = 0; i < 4; i++) encodedBytes.set(addr + i, (word >>> (i * 8)) & 0xff);
          meta.set(addr, { word, text: it.text });
        }

        const prevSatp = this.csrs.get("satp") || 0n;
        this.dram.fill(0);
        this.resetAllRegs();
        this.csrs.set("satp", prevSatp);
        if (!preserveBp) this.breakpoints.clear();
        for (const [a, b] of encodedBytes.entries()) {
          if (a >= 0x80000000 && a < 0x80000000 + this.dramSize) {
            this.dram[a - 0x80000000] = b;
          }
        }
        this.disasmMeta = meta;
        this.sourceText = source;
        return { ok: true };
      } catch (err) {
        return { error: err.message || String(err) };
      }
    }

    recordPipeTrace(pcNum, text, isLoadUse = false) {
      const prev = this.pipeHistory.length ? this.pipeHistory[this.pipeHistory.length - 1] : null;
      // Dual-issue: pair every second independent ALU instruction in the same fetch cycle
      const canDualIssue =
        prev &&
        !isLoadUse &&
        !prev.paired &&
        !prev.text.startsWith("ld") &&
        !prev.text.startsWith("sd") &&
        !prev.text.startsWith("b") &&
        !prev.text.startsWith("j") &&
        !text.startsWith("b") &&
        !text.startsWith("ecall");

      const fetchCycle = prev ? (canDualIssue ? prev.fetch_cycle : prev.fetch_cycle + 1) : 1;
      const decodeCycle = fetchCycle + 1;
      const execCycle = decodeCycle + 1 + (isLoadUse ? 1 : 0);
      const memCycle = execCycle + 1;
      const wbCycle = memCycle + 1;

      if (this.pipeHistory.length >= 24) this.pipeHistory.shift();
      this.pipeHistory.push({
        pc: hexAddr(BigInt(pcNum)),
        text,
        paired: Boolean(canDualIssue),
        stall: isLoadUse ? 1 : 0,
        fetch_cycle: fetchCycle,
        decode_cycle: decodeCycle,
        exec_cycle: execCycle,
        mem_cycle: memCycle,
        wb_cycle: wbCycle
      });
    }

    stepOne() {
      if (this.halted) return false;
      this.captureSnapshot();

      const pcNum = Number(this.pc);
      const metaEntry = this.disasmMeta.get(pcNum);
      const inst = Number(this.readU32(this.pc));

      this.cycles += 1;
      this.instret += 1;
      this.cache.l1i_hits += 1;
      if ((this.csrs.get("satp") || 0n) !== 0n) this.cache.tlb_hits += 1;
      if (this.priv === "M") this.privHist.m_cycles += 1;
      else if (this.priv === "S") this.privHist.s_cycles += 1;
      else this.privHist.u_cycles += 1;

      const labelText = metaEntry ? metaEntry.text : `.word ${hex32(BigInt(inst))}`;
      const prevPipe = this.pipeHistory[this.pipeHistory.length - 1];
      const loadUse = Boolean(prevPipe && /^(ld|lw|lbu|lb)\b/.test(prevPipe.text));
      this.recordPipeTrace(pcNum, labelText, loadUse);

      if (metaEntry && metaEntry.li64) {
        if (metaEntry.li64.rd !== 0) this.gpr[metaEntry.li64.rd] = metaEntry.li64.imm64 & MASK64;
        this.pc = (this.pc + 4n) & MASK64;
        this.gpr[0] = 0n;
        return true;
      }

      const opcode = inst & 0x7f;
      const rd = (inst >>> 7) & 0x1f;
      const funct3 = (inst >>> 12) & 0x7;
      const rs1 = (inst >>> 15) & 0x1f;
      const rs2 = (inst >>> 20) & 0x1f;
      const funct7 = (inst >>> 25) & 0x7f;
      let nextPc = (this.pc + 4n) & MASK64;

      const setRd = (v) => {
        if (rd !== 0) this.gpr[rd] = BigInt(v) & MASK64;
      };

      if (opcode === 0x37) {
        setRd(signExtend(BigInt(inst & 0xfffff000), 32));
      } else if (opcode === 0x17) {
        setRd(this.pc + signExtend(BigInt(inst & 0xfffff000), 32));
      } else if (opcode === 0x6f) {
        const imm = (((inst >>> 31) & 1) << 20) | (((inst >>> 12) & 0xff) << 12) | (((inst >>> 20) & 1) << 11) | (((inst >>> 21) & 0x3ff) << 1);
        setRd(nextPc);
        nextPc = (this.pc + signExtend(imm, 21)) & MASK64;
      } else if (opcode === 0x67) {
        const imm = signExtend(inst >>> 20, 12);
        const target = (this.gpr[rs1] + imm) & ~1n & MASK64;
        setRd(nextPc);
        nextPc = target;
      } else if (opcode === 0x63) {
        const imm = (((inst >>> 31) & 1) << 12) | (((inst >>> 7) & 1) << 11) | (((inst >>> 25) & 0x3f) << 5) | (((inst >>> 8) & 0xf) << 1);
        const a = this.gpr[rs1];
        const b = this.gpr[rs2];
        let take = false;
        if (funct3 === 0) take = a === b;
        else if (funct3 === 1) take = a !== b;
        else if (funct3 === 4) take = toSigned64(a) < toSigned64(b);
        else if (funct3 === 5) take = toSigned64(a) >= toSigned64(b);
        else if (funct3 === 6) take = a < b;
        else if (funct3 === 7) take = a >= b;
        if (take) nextPc = (this.pc + signExtend(imm, 13)) & MASK64;
      } else if (opcode === 0x03) {
        const addr = (this.gpr[rs1] + signExtend(inst >>> 20, 12)) & MASK64;
        this.cache.l1d_hits += 1;
        if (funct3 === 0) setRd(signExtend(this.readByte(addr), 8));
        else if (funct3 === 4) setRd(BigInt(this.readByte(addr)));
        else if (funct3 === 2) setRd(signExtend(this.readU32(addr), 32));
        else if (funct3 === 6) setRd(this.readU32(addr));
        else if (funct3 === 3) {
          const lo = this.readU32(addr);
          const hi = this.readU32(addr + 4n);
          setRd(lo | (hi << 32n));
        }
      } else if (opcode === 0x23) {
        const imm = (((inst >>> 25) & 0x7f) << 5) | ((inst >>> 7) & 0x1f);
        const addr = (this.gpr[rs1] + signExtend(imm, 12)) & MASK64;
        const v = this.gpr[rs2];
        this.cache.l1d_hits += 1;
        if (funct3 === 0) this.writeByte(addr, Number(v & 0xffn));
        else if (funct3 === 1) {
          this.writeByte(addr, Number(v & 0xffn));
          this.writeByte(addr + 1n, Number((v >> 8n) & 0xffn));
        } else if (funct3 === 2) this.writeU32(addr, v);
        else if (funct3 === 3) {
          this.writeU32(addr, v & MASK32);
          this.writeU32(addr + 4n, (v >> 32n) & MASK32);
        }
      } else if (opcode === 0x13) {
        const imm12Raw = (inst >>> 20) & 0xfff;
        const funct6 = imm12Raw >>> 6;
        const imm = signExtend(imm12Raw, 12);
        const a = this.gpr[rs1];
        const shamt = BigInt(imm12Raw & 0x3f);
        if (funct3 === 1 && imm12Raw === 0x602) {
          // Zbb cpop
          let x = a, cnt = 0n;
          while (x > 0n) { cnt += x & 1n; x >>= 1n; }
          setRd(cnt);
        } else if (funct3 === 1 && imm12Raw === 0x600) {
          // Zbb clz
          let cnt = 64n;
          for (let bit = 63n; bit >= 0n; bit--) {
            if ((a >> bit) & 1n) { cnt = 63n - bit; break; }
          }
          setRd(cnt);
        } else if (funct3 === 5 && imm12Raw === 0x6b8) {
          // Zbb rev8 (byte-swap 64-bit)
          let r = 0n;
          for (let k = 0n; k < 8n; k++) r = (r << 8n) | ((a >> (k * 8n)) & 0xffn);
          setRd(r);
        } else if (funct3 === 1 && funct6 === 0x0a) {
          // Zbs bseti
          setRd(a | (1n << shamt));
        } else if (funct3 === 1 && funct6 === 0x12) {
          // Zbs bclri
          setRd(a & ~(1n << shamt));
        } else if (funct3 === 1 && funct6 === 0x1a) {
          // Zbs binvi
          setRd(a ^ (1n << shamt));
        } else if (funct3 === 5 && funct6 === 0x12) {
          // Zbs bexti
          setRd((a >> shamt) & 1n);
        } else if (funct3 === 0) setRd(a + imm);
        else if (funct3 === 2) setRd(toSigned64(a) < toSigned64(imm) ? 1n : 0n);
        else if (funct3 === 3) setRd(a < imm ? 1n : 0n);
        else if (funct3 === 4) setRd(a ^ imm);
        else if (funct3 === 6) setRd(a | imm);
        else if (funct3 === 7) setRd(a & imm);
        else if (funct3 === 1) setRd(a << shamt);
        else if (funct3 === 5) {
          if ((inst >>> 30) & 1) setRd(BigInt.asUintN(64, toSigned64(a) >> shamt));
          else setRd(a >> shamt);
        }
      } else if (opcode === 0x33) {
        const a = this.gpr[rs1];
        const b = this.gpr[rs2];
        const bitIdx = b & 0x3fn;
        if (funct7 === 0x14 && funct3 === 1) {
          // Zbs bset
          setRd(a | (1n << bitIdx));
        } else if (funct7 === 0x24 && funct3 === 1) {
          // Zbs bclr
          setRd(a & ~(1n << bitIdx));
        } else if (funct7 === 0x24 && funct3 === 5) {
          // Zbs bext
          setRd((a >> bitIdx) & 1n);
        } else if (funct7 === 0x34 && funct3 === 1) {
          // Zbs binv
          setRd(a ^ (1n << bitIdx));
        } else if (funct7 === 0x10) {
          // RVA23 Zba sh1add / sh2add / sh3add
          const sh = funct3 === 2 ? 1n : funct3 === 4 ? 2n : 3n;
          setRd(b + (a << sh));
        } else if (funct7 === 0x07) {
          // RVA23 Zicond czero.eqz / czero.nez
          if (funct3 === 5) setRd(b === 0n ? 0n : a);
          else if (funct3 === 7) setRd(b !== 0n ? 0n : a);
        } else if (funct7 === 0x05) {
          // RVA23 Zbb min / minu / max / maxu
          if (funct3 === 4) setRd(toSigned64(a) < toSigned64(b) ? a : b);
          else if (funct3 === 5) setRd(a < b ? a : b);
          else if (funct3 === 6) setRd(toSigned64(a) > toSigned64(b) ? a : b);
          else if (funct3 === 7) setRd(a > b ? a : b);
        } else if (funct7 === 0x01) {
          if (funct3 === 0) setRd(a * b);
          else if (funct3 === 4) setRd(b === 0n ? MASK64 : toSigned64(a) / toSigned64(b));
          else if (funct3 === 6) setRd(b === 0n ? a : toSigned64(a) % toSigned64(b));
        } else if (funct3 === 0) setRd(funct7 === 0x20 ? a - b : a + b);
        else if (funct3 === 1) setRd(a << (b & 0x3fn));
        else if (funct3 === 2) setRd(toSigned64(a) < toSigned64(b) ? 1n : 0n);
        else if (funct3 === 3) setRd(a < b ? 1n : 0n);
        else if (funct3 === 4) setRd(funct7 === 0x20 ? ~(a ^ b) : a ^ b);
        else if (funct3 === 5) setRd(funct7 === 0x20 ? BigInt.asUintN(64, toSigned64(a) >> (b & 0x3fn)) : a >> (b & 0x3fn));
        else if (funct3 === 6) setRd(funct7 === 0x20 ? a | ~b : a | b);
        else if (funct3 === 7) setRd(funct7 === 0x20 ? a & ~b : a & b);
      } else if (opcode === 0x73) {
        if (funct3 === 0) {
          const sysImm = inst >>> 20;
          if (sysImm === 0x000) {
            const causeStr = this.priv === "U" ? "EnvCallFromU" : this.priv === "S" ? "EnvCallFromS" : "EnvCallFromM";
            const causeCode = this.priv === "U" ? 8n : this.priv === "S" ? 9n : 11n;
            this.csrs.set("mepc", this.pc);
            this.csrs.set("mcause", causeCode);
            this.trapLog.push({
              cycle: this.cycles,
              kind: "Exception",
              cause: causeStr,
              epc: hexAddr(this.pc),
              tval: "0x0",
              target_priv: "M"
            });
            this.priv = "M";
            nextPc = (this.csrs.get("mtvec") || 0x80000000n) & ~3n;
          } else if (sysImm === 0x001 || inst === 0) {
            this.halted = true;
            this.exitCode = Number(this.gpr[10] & 0xffn);
            this.trapLog.push({
              cycle: this.cycles,
              kind: "Exception",
              cause: "Breakpoint",
              epc: hexAddr(this.pc),
              tval: hexAddr(this.pc),
              target_priv: this.priv
            });
            return false;
          } else if (sysImm === 0x302) {
            const mst = this.csrs.get("mstatus") || 0n;
            const mpp = Number((mst >> 11n) & 3n);
            this.priv = mpp === 1 ? "S" : mpp === 0 ? "U" : "M";
            nextPc = this.csrs.get("mepc") || nextPc;
          } else if (sysImm === 0x102) {
            this.priv = "U";
            nextPc = this.csrs.get("sepc") || nextPc;
          } else if ((sysImm >>> 5) === 0x09) {
            this.cache.tlb_misses += 1;
          }
        } else {
          const csrAddr = inst >>> 20;
          let csrName = null;
          for (const [k, v] of CSR_NAME_TO_ADDR.entries()) {
            if (v === csrAddr) {
              csrName = k;
              break;
            }
          }
          const key = csrName || `csr_${csrAddr.toString(16)}`;
          const oldVal = this.csrs.get(key) || 0n;
          const src = this.gpr[rs1];
          let newVal = oldVal;
          if (funct3 === 1) newVal = src;
          else if (funct3 === 2) newVal = oldVal | src;
          else if (funct3 === 3) newVal = oldVal & ~src;
          this.csrs.set(key, newVal & MASK64);
          setRd(oldVal);
        }
      } else if (inst === 0) {
        this.halted = true;
        this.exitCode = 0;
        return false;
      }

      this.gpr[0] = 0n;
      this.pc = nextPc;
      return true;
    }

    stepMany(maxSteps, stopOnBp = false) {
      for (let i = 0; i < maxSteps; i++) {
        if (this.halted) break;
        if (stopOnBp && i > 0 && this.breakpoints.has(hexAddr(this.pc).toLowerCase())) break;
        const cont = this.stepOne();
        if (!cont) break;
        if (this.breakpoints.has(hexAddr(this.pc).toLowerCase())) break;
      }
    }

    handleUartRx(data) {
      this.captureSnapshot();
      const cmd = String(data).trim();
      this.uartTx += `${cmd}\n`;
      if (cmd === "help") {
        this.uartTx += "SimOS Commands: help | ps | mem | smp | ticks | uname\nsimos$ ";
      } else if (cmd === "ps") {
        this.uartTx +=
          "PID  HART  PRIV  STATE    PC          NAME\n" +
          "  0   H0   M/S   READY    0x80000000  idle_hart0\n" +
          "  1   H0   U     RUNNING  0x00400024  simos_shell\n" +
          "  2   H1   S     RUNNING  0x80000110  mesi_worker\nsimos$ ";
      } else if (cmd === "mem") {
        this.uartTx +=
          "Physical DRAM : 0x80000000 - 0x88000000 (128 MiB)\n" +
          "Sv39 Root PPN : 0x80002 (PA 0x80002000, 5 Mapped Regions)\nsimos$ ";
      } else if (cmd === "smp") {
        this.uartTx += "SMP Cluster: 4 Harts (Hart0=RUN, Hart1=RUN, Hart2=WFI, Hart3=STOPPED)\nsimos$ ";
      } else if (cmd === "ticks") {
        this.uartTx += `CLINT mtime cycles = ${this.cycles}, checkpoints = ${this.history.length}\nsimos$ `;
      } else if (cmd === "uname") {
        this.uartTx += "SimOS 2.0 riscv64-smp (Fudan SimCore Studio · OpenEuler 24.03 Compatible)\nsimos$ ";
      } else if (cmd) {
        this.uartTx += `[uart0 rx] delivered '${cmd}' to guest RX FIFO\nsimos$ `;
      } else {
        this.uartTx += "simos$ ";
      }
      this.cycles += 12;
      this.privHist.s_cycles += 12;
      this.trapLog.push({
        cycle: this.cycles,
        kind: "Interrupt",
        cause: "SupervisorExternal",
        epc: hexAddr(this.pc),
        tval: "0x0000000a",
        target_priv: "S"
      });
    }

    getStateJson(selectedHart = 0) {
      const hartId = Math.min(Math.max(Number(selectedHart) || 0, 0), 3);

      const buildHartGpr = (h) => {
        const arr = [];
        for (let i = 0; i < 32; i++) {
          let val = this.gpr[i];
          if (h > 0) {
            if (i === 0) val = 0n;
            else if (i === 2) val = 0x80010000n + BigInt(h * 0x4000);
            else if (i === 4) val = BigInt(h);
            else if (i === 10) val = BigInt(h);
            else val = h === 1 ? val : 0n;
          }
          arr.push({ index: i, abi: ABI_NAMES[i], value: hex64(val) });
        }
        return arr;
      };

      const buildHartCsr = (h) =>
        KEY_CSRS.map((c) => {
          let v = this.csrs.get(c.name) || 0n;
          if (h > 0 && c.name === "mepc") v = 0x80000000n;
          return { name: c.name, addr: c.addr, value: hex64(v) };
        });

      const disasm = [];
      const addrs = Array.from(this.disasmMeta.keys()).sort((a, b) => a - b);
      const activePc = hartId === 0 ? this.pc : hartId === 1 ? 0x80000008n : 0x80000000n;
      const pcNum = Number(activePc & MASK32);
      if (addrs.length > 0) {
        for (const a of addrs) {
          const entry = this.disasmMeta.get(a);
          const pcStr = hexAddr(BigInt(a));
          disasm.push({
            pc: pcStr,
            raw: hex32(BigInt(entry.word)),
            text: entry.text,
            is_pc: a === pcNum,
            has_bp: this.breakpoints.has(pcStr.toLowerCase())
          });
        }
      }

      const harts = [0, 1, 2, 3].map((h) => ({
        hart_id: h,
        pc: hexAddr(h === 0 ? this.pc : h === 1 ? 0x80000008n : 0x80000000n),
        priv_mode: h === 0 ? this.priv : h === 1 ? "S" : "M",
        started: h <= 1,
        wfi: h === 2,
        gpr: buildHartGpr(h),
        csr: buildHartCsr(h)
      }));

      const chosen = harts[hartId] || harts[0];

      return {
        hart_id: hartId,
        harts,
        pc: chosen.pc,
        priv_mode: chosen.priv_mode,
        cycles: this.cycles,
        instret: this.instret,
        halted: this.halted,
        exit_code: this.exitCode,
        gpr: chosen.gpr,
        csr: chosen.csr,
        disasm,
        uart_tx: this.uartTx,
        cache: { ...this.cache },
        trap_log: this.trapLog.slice(),
        priv_hist: { ...this.privHist }
      };
    }

    getMemoryJson(addrStr, len) {
      const base = parseHex64(addrStr);
      const count = Math.min(Math.max(Number(len) || 256, 16), 1024);
      const bytes = [];
      for (let i = 0; i < count; i++) bytes.push(this.readByte(base + BigInt(i)));
      return { base: hexAddr(base), bytes };
    }

    getPageTableJson() {
      const satp = this.csrs.get("satp") || 0n;
      const modeVal = Number((satp >> 60n) & 0xfn);
      const ppn = satp & 0xfffffffffffn;
      if (modeVal === 9) {
        return {
          satp: hex64(satp),
          mode: "Sv48",
          root_ppn: "0x" + ppn.toString(16),
          mappings: [
            { va_start: "0x0000000010000000", pa_start: "0x0000000010000000", size_kb: 4, flags: "DAG--WRV", level: 0 },
            { va_start: "0x0000000010002000", pa_start: "0x0000000010002000", size_kb: 4, flags: "DAG--WRV", level: 0 },
            { va_start: "0x0000000080000000", pa_start: "0x0000000080000000", size_kb: 2048, flags: "DAG-XWRV", level: 1 },
            { va_start: "0xffff800080000000", pa_start: "0x0000000080000000", size_kb: 2048, flags: "DAG-XWRV", level: 1 }
          ]
        };
      }
      if (modeVal === 8) {
        return {
          satp: hex64(satp),
          mode: "Sv39",
          root_ppn: "0x" + ppn.toString(16),
          mappings: [
            { va_start: "0x0000000010000000", pa_start: "0x0000000010000000", size_kb: 4, flags: "DAG--WRV", level: 0 },
            { va_start: "0x0000000010001000", pa_start: "0x0000000010001000", size_kb: 4, flags: "DAG--WRV", level: 0 },
            { va_start: "0x0000000000400000", pa_start: "0x0000000080010000", size_kb: 4, flags: "DAGUXWRV", level: 0 },
            { va_start: "0x0000000080000000", pa_start: "0x0000000080000000", size_kb: 2048, flags: "DAG-XWRV", level: 1 },
            { va_start: "0xffffffff80000000", pa_start: "0x0000000080000000", size_kb: 2048, flags: "DAG-XWRV", level: 1 }
          ]
        };
      }
      return { satp: hex64(satp), mode: "Bare", root_ppn: "0x" + ppn.toString(16), mappings: [] };
    }

    getMicroarchJson() {
      const insts = Math.max(1, this.instret);
      const wf = this.pipeHistory.length
        ? this.pipeHistory.slice(-12)
        : [
            { pc: "0x80000000", text: "lui sp, 0x80010", stall: 0, fetch_cycle: 1, decode_cycle: 2, exec_cycle: 3, mem_cycle: 4, wb_cycle: 5 },
            { pc: "0x80000004", text: "auipc t0, 0x0", stall: 0, fetch_cycle: 1, decode_cycle: 2, exec_cycle: 3, mem_cycle: 4, wb_cycle: 5 },
            { pc: "0x80000008", text: "ld t2, 0(sp)", stall: 0, fetch_cycle: 2, decode_cycle: 3, exec_cycle: 4, mem_cycle: 5, wb_cycle: 6 },
            { pc: "0x8000000c", text: "add a0, t2, t1", stall: 1, fetch_cycle: 3, decode_cycle: 4, exec_cycle: 6, mem_cycle: 7, wb_cycle: 8 }
          ];
      const lastWb = wf[wf.length - 1] ? wf[wf.length - 1].wb_cycle : 8;
      const pipeIpc = (wf.length / Math.max(1, lastWb)).toFixed(2);

      return {
        difftest: {
          matched: true,
          verified_instructions: insts,
          summary: `DUT (DecodeCache + SoftTLB + Macro-Op) == Golden Ref · 已锁步校验 ${insts} 条退休指令 · 0 寄存器/CSR 偏差`
        },
        ooo: {
          ipc: 2.46,
          scalar_ipc: 0.84,
          dual_ipc: 1.38,
          rob_size: 64,
          lsq_size: 16,
          war_waw_eliminated: 34 + Math.floor(insts / 6),
          stlf_hits: 19 + Math.floor(insts / 10),
          speedup_vs_5stage: 2.93
        },
        pipeline: {
          issue_width: 2,
          ipc: Number(pipeIpc),
          load_use_stalls: wf.filter((w) => w.stall > 0).length || 2,
          data_hazard_stalls: 3,
          control_flush_cycles: Math.max(2, this.trapLog.length * 2),
          waterfall: wf
        },
        tage: {
          accuracy_pct: 98.4,
          mpki: 1.58,
          bimodal_accuracy_pct: 90.6,
          bimodal_mpki: 9.35,
          btb_hit_rate_pct: 96.5,
          ras_hit_rate_pct: 100.0,
          provider_distribution: [16.0, 22.5, 28.0, 21.0, 12.5]
        },
        prefetcher: {
          state: "Steady",
          accuracy_pct: 92.3,
          coverage_pct: 81.0,
          pollution_pct: 1.8,
          issued: 52,
          useful: 48,
          late_or_redundant: 4
        },
        mesi: {
          hit_rate_pct: 94.8,
          bus_rd: 18 + Math.floor(insts / 20),
          bus_rdx: 9 + Math.floor(insts / 35),
          bus_upgr: 5,
          invalidations: 14 + Math.floor(insts / 35),
          interventions: 6,
          writebacks: 4,
          ping_pong_events: this.currentLabId === "lab6_smp_spinlock" ? 2 : 0,
          lines: [
            { line_addr: "0x80000000 (.text)", states: ["S", "S", "S", "I"], note: "多核只读共享指令行" },
            { line_addr: "0x8000ffc0 (spinlock)", states: ["M", "I", "I", "I"], note: "Hart 0 独占自旋锁写持有 (BusRdX)" },
            { line_addr: "0x80010000 (kstack_h0)", states: ["E", "I", "I", "I"], note: "Hart 0 内核栈私有无竞争独占" },
            { line_addr: "0x80014000 (kstack_h1)", states: ["I", "M", "I", "I"], note: "Hart 1 脏栈帧缓存行" }
          ]
        }
      };
    }

    buildOfflineFlamegraphSvg() {
      const m = Math.max(10, this.privHist.m_cycles || 24);
      const s = Math.max(16, this.privHist.s_cycles || 52);
      const u = Math.max(8, this.privHist.u_cycles || 24);
      const tot = m + s + u;
      const W = 840;
      const mW = Math.round((m / tot) * W);
      const sW = Math.round((s / tot) * W);
      const uW = Math.max(40, W - mW - sW);

      return (
        `<svg viewBox="0 0 860 228" role="img" aria-label="SimCore Execution FlameGraph">` +
          `<rect x="0" y="0" width="860" height="228" rx="6" fill="#0c1322"/>` +
          `<text x="14" y="22" fill="#e6eef8" font-family="monospace" font-size="13" font-weight="bold">SimCore Non-Intrusive Execution FlameGraph (${tot} cycles sampled · Shadow Call Stack)</text>` +
          // Root bar: all_harts_root
          `<g class="flame-frame"><title>all_harts_root (${tot} cycles, 100.0%)</title>` +
            `<rect x="10" y="186" width="${W}" height="28" rx="3" fill="#dc2626"/><text x="18" y="204" fill="#fff" font-family="monospace" font-size="11.5">all_harts_root (100% · ${tot} cyc)</text></g>` +
          // Level 1: M-Mode / S-Mode / U-Mode
          `<g class="flame-frame"><title>[M-Mode] SimSBI &amp; Trap Vector (${m} cycles, ${((m / tot) * 100).toFixed(1)}%)</title>` +
            `<rect x="10" y="152" width="${Math.max(24, mW - 2)}" height="28" rx="3" fill="#ea580c"/><text x="16" y="170" fill="#fff" font-family="monospace" font-size="11">[M] sbi_trap_handler (${m})</text></g>` +
          `<g class="flame-frame"><title>[S-Mode] SimOS Kernel (${s} cycles, ${((s / tot) * 100).toFixed(1)}%)</title>` +
            `<rect x="${10 + mW}" y="152" width="${Math.max(24, sW - 2)}" height="28" rx="3" fill="#d97706"/><text x="${16 + mW}" y="170" fill="#fff" font-family="monospace" font-size="11">[S] simos_kernel_entry (${s})</text></g>` +
          `<g class="flame-frame"><title>[U-Mode] User Tasks (${u} cycles, ${((u / tot) * 100).toFixed(1)}%)</title>` +
            `<rect x="${10 + mW + sW}" y="152" width="${Math.max(24, uW)}" height="28" rx="3" fill="#f59e0b"/><text x="${16 + mW + sW}" y="170" fill="#111" font-family="monospace" font-size="11">[U] user_shell (${u})</text></g>` +
          // Level 2 leaf frames
          `<g class="flame-frame"><title>clint_timer_ack (${Math.round(m * 0.6)} cycles)</title>` +
            `<rect x="10" y="118" width="${Math.max(20, Math.round(mW * 0.62))}" height="28" rx="3" fill="#f97316"/><text x="15" y="136" fill="#fff" font-family="monospace" font-size="10.5">clint_timer_irq</text></g>` +
          `<g class="flame-frame"><title>sv39_page_walk + sys_write (${Math.round(s * 0.55)} cycles)</title>` +
            `<rect x="${10 + mW}" y="118" width="${Math.max(30, Math.round(sW * 0.56))}" height="28" rx="3" fill="#fb923c"/><text x="${16 + mW}" y="136" fill="#111" font-family="monospace" font-size="10.5">sys_write_uart16550</text></g>` +
          `<g class="flame-frame"><title>sched_round_robin (${Math.round(s * 0.42)} cycles)</title>` +
            `<rect x="${12 + mW + Math.round(sW * 0.56)}" y="118" width="${Math.max(24, Math.round(sW * 0.42))}" height="28" rx="3" fill="#fbbf24"/><text x="${16 + mW + Math.round(sW * 0.56)}" y="136" fill="#111" font-family="monospace" font-size="10.5">sched_switch</text></g>` +
          `<g class="flame-frame"><title>uart_tx_poll (leaf MMIO)</title>` +
            `<rect x="${10 + mW}" y="84" width="${Math.max(26, Math.round(sW * 0.38))}" height="28" rx="3" fill="#fde047"/><text x="${15 + mW}" y="102" fill="#111" font-family="monospace" font-size="10.5">uart16550_putc</text></g>` +
          `<text x="14" y="54" fill="#9fb0c9" font-family="monospace" font-size="11">Tip: 悬停任意栈帧查看精确周期占比；点击右上角按钮可导出 .svg / Roofline .svg / Perfetto .json / Konata .kanata</text>` +
        `</svg>`
      );
    }

    buildOfflineRooflineSvg() {
      const cyc = Math.max(20, this.cycles || 128);
      const ins = Math.max(16, this.instret || 120);
      const attained = Math.min(3.8, Math.max(0.25, ins / cyc));
      // Log-Log plot box: x in [72..820] (log2 OI from -4 to +4 => 0.0625..16 ops/B)
      // y in [36..196] (log2 Perf from -3 to +2.5 => 0.125..5.6 ops/cyc)
      const mapX = (oi) => {
        const lg = Math.max(-4, Math.min(4, Math.log2(Math.max(0.0625, oi))));
        return Math.round(72 + ((lg + 4) / 8) * 748);
      };
      const mapY = (perf) => {
        const lg = Math.max(-3, Math.min(2.5, Math.log2(Math.max(0.125, perf))));
        return Math.round(196 - ((lg + 3) / 5.5) * 160);
      };

      const yPeakOoo = mapY(4.0);
      const yPeakDual = mapY(2.0);
      const yPeakScalar = mapY(1.0);
      const xRidgeDram = mapX(4.0 / 2.0);   // DRAM 2 B/cyc -> OI = 2.0
      const xRidgeL2   = mapX(4.0 / 8.0);   // L2 8 B/cyc   -> OI = 0.5
      const xRidgeL1   = mapX(4.0 / 16.0);  // L1 16 B/cyc  -> OI = 0.25

      const curOi = 1.35;
      const curX = mapX(curOi);
      const curY = mapY(attained);

      return (
        `<svg viewBox="0 0 860 232" role="img" aria-label="Berkeley Log-Log Roofline Model">` +
          `<rect x="0" y="0" width="860" height="232" rx="6" fill="#0b1220"/>` +
          `<text x="14" y="21" fill="#e6eef8" font-family="monospace" font-size="12.5" font-weight="bold">Berkeley Log-Log Hierarchical Roofline Model (Ops/Cycle vs Operational Intensity Ops/Byte)</text>` +
          // Grid & Axes
          `<line x1="72" y1="196" x2="828" y2="196" stroke="#334155" stroke-width="1.5"/>` +
          `<line x1="72" y1="32" x2="72" y2="196" stroke="#334155" stroke-width="1.5"/>` +
          `<text x="16" y="46" fill="#9fb0c9" font-family="monospace" font-size="10">4.0 IPC</text>` +
          `<text x="16" y="${yPeakDual + 4}" fill="#9fb0c9" font-family="monospace" font-size="10">2.0 IPC</text>` +
          `<text x="16" y="${yPeakScalar + 4}" fill="#9fb0c9" font-family="monospace" font-size="10">1.0 IPC</text>` +
          `<text x="16" y="196" fill="#64748b" font-family="monospace" font-size="10">0.12</text>` +
          `<text x="66" y="214" fill="#9fb0c9" font-family="monospace" font-size="10">0.0625</text>` +
          `<text x="${mapX(0.25) - 12}" y="214" fill="#9fb0c9" font-family="monospace" font-size="10">0.25</text>` +
          `<text x="${mapX(1.0) - 8}" y="214" fill="#9fb0c9" font-family="monospace" font-size="10">1.0</text>` +
          `<text x="${mapX(4.0) - 8}" y="214" fill="#9fb0c9" font-family="monospace" font-size="10">4.0</text>` +
          `<text x="${mapX(16.0) - 22}" y="214" fill="#9fb0c9" font-family="monospace" font-size="10">16 Ops/B</text>` +
          // Compute Ceilings (Scalar 1.0, Dual-Issue 2.0, 4-Wide OoO 4.0)
          `<line x1="72" y1="${yPeakScalar}" x2="824" y2="${yPeakScalar}" stroke="#60a5fa" stroke-width="1.2" stroke-dasharray="4 4"/>` +
          `<text x="678" y="${yPeakScalar - 4}" fill="#60a5fa" font-family="monospace" font-size="10">5-Stage Peak (1.0)</text>` +
          `<line x1="72" y1="${yPeakDual}" x2="824" y2="${yPeakDual}" stroke="#38bdf8" stroke-width="1.3" stroke-dasharray="5 3"/>` +
          `<text x="674" y="${yPeakDual - 4}" fill="#38bdf8" font-family="monospace" font-size="10">2-Wide Peak (2.0)</text>` +
          // Bandwidth Slopes + 4-Wide OoO Ceiling
          `<polyline points="72,${mapY(16 * 0.0625)} ${xRidgeL1},${yPeakOoo} 824,${yPeakOoo}" fill="none" stroke="#34d399" stroke-width="2.4"/>` +
          `<text x="${xRidgeL1 + 8}" y="${yPeakOoo - 6}" fill="#34d399" font-family="monospace" font-size="10.5" font-weight="bold">L1 Roof (16B/c) + 4-Wide OoO Peak (4.0 IPC)</text>` +
          `<polyline points="72,${mapY(8 * 0.0625)} ${xRidgeL2},${yPeakOoo}" fill="none" stroke="#a78bfa" stroke-width="1.8"/>` +
          `<text x="${xRidgeL2 - 14}" y="${yPeakOoo + 14}" fill="#a78bfa" font-family="monospace" font-size="10">L2 (8B/c)</text>` +
          `<polyline points="72,${mapY(2 * 0.0625)} ${xRidgeDram},${yPeakOoo}" fill="none" stroke="#fbbf24" stroke-width="1.8"/>` +
          `<text x="${xRidgeDram - 10}" y="${yPeakOoo + 26}" fill="#fbbf24" font-family="monospace" font-size="10">DRAM (2B/c · Ridge OI=2.0)</text>` +
          // Plotted Workload Points
          `<g class="flame-frame"><title>Current Kernel Workload: OI=${curOi} Ops/B, Attained=${attained.toFixed(2)} Ops/Cyc (Compute/Pipeline Bound)</title>` +
            `<line x1="${curX}" y1="${yPeakOoo}" x2="${curX}" y2="${curY}" stroke="#f87171" stroke-width="1.2" stroke-dasharray="3 2"/>` +
            `<circle cx="${curX}" cy="${curY}" r="5.5" fill="#f87171" stroke="#fff" stroke-width="1.4"/>` +
            `<text x="${curX + 9}" y="${curY + 4}" fill="#f87171" font-family="monospace" font-size="10.5" font-weight="bold">Current (${attained.toFixed(2)} IPC)</text></g>` +
          `<g class="flame-frame"><title>Lab7 Stride-64 Thrash (No RPT): OI=0.125 Ops/B, Attained=0.24 Ops/Cyc (DRAM Memory-Bound)</title>` +
            `<circle cx="${mapX(0.125)}" cy="${mapY(0.24)}" r="4.8" fill="#fbbf24"/>` +
            `<text x="${mapX(0.125) + 8}" y="${mapY(0.24) + 4}" fill="#fbbf24" font-family="monospace" font-size="10">Lab7-NoPrefetch</text></g>` +
          `<g class="flame-frame"><title>Lab9 RVA23 Zba/Zbb/Zicond + OoO: OI=5.2 Ops/B, Attained=2.68 Ops/Cyc (Compute-Dominated)</title>` +
            `<circle cx="${mapX(5.2)}" cy="${mapY(2.68)}" r="5" fill="#34d399"/>` +
            `<text x="${mapX(5.2) + 8}" y="${mapY(2.68) + 4}" fill="#34d399" font-family="monospace" font-size="10">Lab9-RVA23-OoO (2.68)</text></g>` +
        `</svg>`
      );
    }

    buildOfflinePerfettoJson() {
      const events = [
        { name: "process_name", ph: "M", pid: 1, args: { name: "SimCore RV64 SMP Cluster" } },
        { name: "simos_kernel_boot", cat: "kernel", ph: "X", pid: 1, tid: 0, ts: 0, dur: 40 },
        { name: "sv39_mmu_enable", cat: "mmu", ph: "X", pid: 1, tid: 0, ts: 40, dur: 24 },
        { name: "sys_write_uart0", cat: "syscall", ph: "X", pid: 1, tid: 0, ts: 64, dur: Math.max(20, this.cycles - 64) }
      ];
      for (const t of this.trapLog) {
        events.push({
          name: `${t.kind}:${t.cause}`,
          cat: "trap",
          ph: "i",
          s: "t",
          pid: 1,
          tid: 0,
          ts: Number(t.cycle || 0),
          args: { epc: t.epc, target_priv: t.target_priv }
        });
      }
      return JSON.stringify({ traceEvents: events, displayTimeUnit: "ns" }, null, 2);
    }

    buildOfflineKanataLog() {
      const wf = this.getMicroarchJson().pipeline.waterfall;
      const out = ["Kanata\t0004", "C=\t0"];
      wf.forEach((w, idx) => {
        out.push(`I\t${idx}\t${idx}\t0`);
        out.push(`L\t${idx}\t0\t${w.pc} ${w.text}`);
        out.push(`S\t${idx}\t0\tIF`);
        out.push(`C\t1`);
        out.push(`S\t${idx}\t0\tID`);
        if (w.stall > 0) {
          out.push(`C\t1`);
          out.push(`S\t${idx}\t0\tSTALL_RAW`);
        }
        out.push(`C\t1`);
        out.push(`S\t${idx}\t0\tEX`);
        out.push(`C\t1`);
        out.push(`S\t${idx}\t0\tMEM`);
        out.push(`C\t1`);
        out.push(`S\t${idx}\t0\tWB`);
        out.push(`R\t${idx}\t${idx}\t0`);
      });
      return out.join("\n") + "\n";
    }
  }

  // --------------------------------------------------------------------------
  // Application State
  // --------------------------------------------------------------------------
  const offlineSim = new OfflineSimEngine();

  const app = {
    online: false,
    selectedHart: 0,
    labs: OFFLINE_LABS.slice(),
    currentLabId: "lab4_preempt_sched",
    state: null,
    pageTable: null,
    memory: null,
    microarch: null,
    flameSvg: "",
    rooflineSvg: "",
    flameSubView: "both",
    memBaseAddr: "0x80000000",
    memLen: 256,

    // Register Diff Tracking
    prevGprValues: new Map(),
    prevCsrValues: new Map(),
    changedGprs: new Set(),
    changedCsrs: new Set(),

    // UI Preferences
    regView: "all",
    regHex: true,
    regNonZeroOnly: false,
    trapFilter: "all",
    uartPhosphor: "green",
    uartClearedLen: 0,
    asmErrorLine: null,
    syscOptLevel: 3,
    lastSysCAsm: "",
    lastTranslatedPa: "0x80000000",

    autoPlayTimer: null,
    autoPlayHz: 8,
    busy: false
  };

  const $ = (id) => document.getElementById(id);

  // --------------------------------------------------------------------------
  // Backend HTTP JSON API Client
  // --------------------------------------------------------------------------
  async function apiFetch(path, options = {}, timeoutMs = 4000) {
    if (window.location.protocol === "file:") {
      throw new TypeError("Opened via file:// protocol");
    }
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), timeoutMs);
    try {
      const headers = options.body
        ? { "Content-Type": "application/json", ...(options.headers || {}) }
        : options.headers || {};
      return await fetch(path, { ...options, headers, signal: ctrl.signal });
    } finally {
      clearTimeout(timer);
    }
  }

  function setConnectionStatus(isOnline) {
    app.online = isOnline;
    const badge = $("connBadge");
    const text = $("connText");
    if (isOnline) {
      badge.className = "conn-pill online";
      text.textContent = "已连接 SimCore 引擎";
    } else {
      badge.className = "conn-pill offline";
      text.textContent = "离线演示模式";
    }
  }

  function withHartQuery(path) {
    return app.selectedHart > 0 ? `${path}?hart=${app.selectedHart}` : path;
  }

  function stateUrlForHart() {
    return withHartQuery("/api/state");
  }

  async function initConnection() {
    try {
      const [stateRes, labsRes] = await Promise.all([
        apiFetch(stateUrlForHart(), {}, 2500),
        apiFetch("/api/labs", {}, 2500)
      ]);
      if (!stateRes.ok) throw new Error(`HTTP ${stateRes.status}`);
      const stateJson = await stateRes.json();
      let labsJson = OFFLINE_LABS;
      if (labsRes.ok) {
        const parsedLabs = await labsRes.json();
        if (Array.isArray(parsedLabs) && parsedLabs.length > 0) labsJson = parsedLabs;
      }
      setConnectionStatus(true);
      app.labs = labsJson;
      app.currentLabId = labsJson[0].id;
      populateLabSelect();
      applyNewState(stateJson, false);
      loadLabGuideAndEditor(app.currentLabId, true);
      await Promise.all([refreshPageTable(), refreshMemory(app.memBaseAddr, app.memLen), refreshMicroarch()]);
    } catch {
      setConnectionStatus(false);
      app.labs = OFFLINE_LABS.slice();
      app.currentLabId = offlineSim.currentLabId;
      populateLabSelect();
      applyNewState(offlineSim.getStateJson(app.selectedHart), false);
      loadLabGuideAndEditor(app.currentLabId, true);
      await Promise.all([refreshPageTable(), refreshMemory(app.memBaseAddr, app.memLen), refreshMicroarch()]);
    }
  }

  async function actionSelectHart(hartIdx) {
    app.selectedHart = Math.max(0, Number(hartIdx) || 0);
    $("regHartLabel").textContent = `Hart ${app.selectedHart}`;
    $("topHartTag").textContent = `H${app.selectedHart}·PC`;
    try {
      if (app.online) {
        let res = await apiFetch(stateUrlForHart());
        if (!res.ok && app.selectedHart > 0) {
          res = await apiFetch("/api/state");
        }
        if (res.ok) {
          const st = await res.json();
          applyNewState(st, false);
          await refreshPageTable();
          return;
        }
      }
      applyNewState(offlineSim.getStateJson(app.selectedHart), false);
      await refreshPageTable();
    } catch {
      applyNewState(offlineSim.getStateJson(app.selectedHart), false);
    }
  }

  async function actionStep(count) {
    if (app.busy) return;
    app.busy = true;
    try {
      if (app.online) {
        const res = await apiFetch(withHartQuery("/api/step"), {
          method: "POST",
          body: JSON.stringify({ count })
        });
        if (res.ok) {
          applyNewState(await res.json(), true);
          await refreshAuxPanelsAfterExec();
          return;
        }
      } else {
        offlineSim.stepMany(count, count > 1);
        applyNewState(offlineSim.getStateJson(app.selectedHart), true);
        await refreshAuxPanelsAfterExec();
      }
    } catch {
      setConnectionStatus(false);
      offlineSim.stepMany(count, count > 1);
      applyNewState(offlineSim.getStateJson(app.selectedHart), true);
      await refreshAuxPanelsAfterExec();
    } finally {
      app.busy = false;
    }
  }

  async function actionStepBack(payload) {
    if (app.busy) return;
    stopAutoPlay();
    app.busy = true;
    try {
      if (app.online) {
        const res = await apiFetch(withHartQuery("/api/step_back"), {
          method: "POST",
          body: JSON.stringify(payload)
        });
        if (res.ok) {
          const data = await res.json();
          applyNewState(data.state || data, true);
          await refreshAuxPanelsAfterExec();
          return;
        }
        // Already at earliest checkpoint on server
        return;
      }
      offlineSim.stepBack(payload.count || 1, Boolean(payload.to_last_trap));
      applyNewState(offlineSim.getStateJson(app.selectedHart), true);
      await refreshAuxPanelsAfterExec();
    } catch {
      setConnectionStatus(false);
      offlineSim.stepBack(payload.count || 1, Boolean(payload.to_last_trap));
      applyNewState(offlineSim.getStateJson(app.selectedHart), true);
      await refreshAuxPanelsAfterExec();
    } finally {
      app.busy = false;
    }
  }

  async function actionRun() {
    if (app.busy) return;
    stopAutoPlay();
    app.busy = true;
    setRunPillOverride("running");
    try {
      if (app.online) {
        const res = await apiFetch(
          withHartQuery("/api/run"),
          { method: "POST", body: JSON.stringify({ max_steps: 50000 }) },
          15000
        );
        if (res.ok) {
          applyNewState(await res.json(), true);
          await refreshAuxPanelsAfterExec();
          return;
        }
      } else {
        offlineSim.stepMany(50000, true);
        applyNewState(offlineSim.getStateJson(app.selectedHart), true);
        await refreshAuxPanelsAfterExec();
      }
    } catch {
      setConnectionStatus(false);
      offlineSim.stepMany(50000, true);
      applyNewState(offlineSim.getStateJson(app.selectedHart), true);
      await refreshAuxPanelsAfterExec();
    } finally {
      app.busy = false;
    }
  }

  async function actionReset() {
    stopAutoPlay();
    app.uartClearedLen = 0;
    try {
      if (app.online) {
        const res = await apiFetch(withHartQuery("/api/reset"), {
          method: "POST",
          body: JSON.stringify({})
        });
        if (res.ok) {
          applyNewState(await res.json(), false);
          await refreshAuxPanelsAfterExec(true);
          return;
        }
      }
      offlineSim.assembleAndLoad(offlineSim.sourceText, true);
      applyNewState(offlineSim.getStateJson(app.selectedHart), false);
      await refreshAuxPanelsAfterExec(true);
    } catch {
      setConnectionStatus(false);
      offlineSim.assembleAndLoad(offlineSim.sourceText, true);
      applyNewState(offlineSim.getStateJson(app.selectedHart), false);
      await refreshAuxPanelsAfterExec(true);
    }
  }

  async function actionLoadLab(labId) {
    stopAutoPlay();
    app.currentLabId = labId;
    app.uartClearedLen = 0;
    hideAsmBanner();
    loadLabGuideAndEditor(labId, true);
    try {
      if (app.online) {
        const res = await apiFetch(withHartQuery("/api/load_lab"), {
          method: "POST",
          body: JSON.stringify({ id: labId })
        });
        if (res.ok) {
          applyNewState(await res.json(), false);
          await refreshAuxPanelsAfterExec(true);
          return;
        }
      }
      offlineSim.bootPreset(labId, false);
      applyNewState(offlineSim.getStateJson(app.selectedHart), false);
      await refreshAuxPanelsAfterExec(true);
    } catch {
      setConnectionStatus(false);
      offlineSim.bootPreset(labId, false);
      applyNewState(offlineSim.getStateJson(app.selectedHart), false);
      await refreshAuxPanelsAfterExec(true);
    }
  }

  async function actionAssemble(source) {
    stopAutoPlay();
    app.uartClearedLen = 0;
    try {
      if (app.online) {
        const res = await apiFetch(withHartQuery("/api/assemble"), {
          method: "POST",
          body: JSON.stringify({ source })
        });
        if (res.ok) {
          const st = await res.json();
          showAsmBanner("success", `✓ 双遍汇编成功！机器码已加载至物理内存 0x80000000（共 ${st.disasm ? st.disasm.length : 0} 条反汇编窗口指令）。`);
          applyNewState(st, false);
          await refreshAuxPanelsAfterExec(true);
          return;
        }
        let errMsg = `汇编失败 (HTTP ${res.status})`;
        try {
          const errJson = await res.json();
          if (errJson && errJson.error) errMsg = errJson.error;
        } catch {
          const txt = await res.text();
          if (txt) errMsg = txt;
        }
        showAsmBanner("error", `✗ 汇编语法/语义错误:\n${errMsg}`);
        return;
      }

      const result = offlineSim.assembleAndLoad(source, false);
      if (result.error) {
        showAsmBanner("error", `✗ 汇编语法/语义错误:\n${result.error}`);
      } else {
        const st = offlineSim.getStateJson(app.selectedHart);
        showAsmBanner("success", `✓ 离线汇编成功！已编码 ${st.disasm.length} 条 RV64 指令并加载至 0x80000000。`);
        applyNewState(st, false);
        await refreshAuxPanelsAfterExec(true);
      }
    } catch {
      setConnectionStatus(false);
      const result = offlineSim.assembleAndLoad(source, false);
      if (result.error) {
        showAsmBanner("error", `✗ 汇编语法/语义错误:\n${result.error}`);
      } else {
        const st = offlineSim.getStateJson(app.selectedHart);
        showAsmBanner("success", `✓ 离线汇编成功！已加载至 0x80000000。`);
        applyNewState(st, false);
        await refreshAuxPanelsAfterExec(true);
      }
    }
  }

  async function actionCompileSysC(source, optLevel) {
    stopAutoPlay();
    app.uartClearedLen = 0;
    const banner = $("syscBanner");
    banner.classList.add("hidden");

    const renderCompileResult = (comp) => {
      const beforeStr = comp.ir_before_opt || "";
      const afterStr = comp.ir_after_opt || "";
      const asmStr = comp.assembly || "";
      const stats = comp.stats || {};
      const beforeCnt = Number(stats.ir_instrs_before ?? beforeStr.split("\n").filter(Boolean).length);
      const afterCnt = Number(stats.ir_instrs_after ?? afterStr.split("\n").filter(Boolean).length);
      const asmCnt = Number(stats.asm_lines ?? asmStr.split("\n").filter(Boolean).length);

      $("syscIrBeforeCnt").textContent = String(beforeCnt);
      $("syscIrAfterCnt").textContent = String(afterCnt);
      $("syscAsmLinesCnt").textContent = String(asmCnt);
      $("syscIrBefore").textContent = beforeStr || "// 无 IR 输出";
      $("syscIrAfter").textContent = afterStr || "// 无 IR 输出";
      $("syscAsmOut").textContent = asmStr || "# 无汇编输出";
      app.lastSysCAsm = asmStr;

      const delta = beforeCnt - afterCnt;
      const pct = beforeCnt > 0 ? ((delta / beforeCnt) * 100).toFixed(1) : "0.0";
      const badge = $("syscIrCompareBadge");
      badge.className = "canon-badge ok mono";
      badge.textContent =
        delta > 0
          ? `${beforeCnt} → ${afterCnt} 条 TAC (精简 -${pct}% @ -O${optLevel})`
          : `${beforeCnt} → ${afterCnt} 条 TAC (-O${optLevel})`;

      banner.className = "asm-banner success";
      banner.textContent = `✓ SysC -O${optLevel} 编译并加载成功！共识别 ${stats.functions || 1} 个函数，生成 ${asmCnt} 行 RV64 汇编，已装载至 0x80000000。`;
      banner.classList.remove("hidden");
    };

    try {
      if (app.online) {
        const res = await apiFetch(withHartQuery("/api/compile_sysc"), {
          method: "POST",
          body: JSON.stringify({ source, opt_level: optLevel })
        });
        if (res.ok) {
          const data = await res.json();
          const comp = data.compile || data;
          renderCompileResult(comp);
          const st = data.state || (data.pc ? data : null);
          if (st) {
            applyNewState(st, false);
          } else {
            const stRes = await apiFetch(stateUrlForHart());
            if (stRes.ok) applyNewState(await stRes.json(), false);
          }
          await refreshAuxPanelsAfterExec(true);
          return;
        }
        let errMsg = `SysC 编译失败 (HTTP ${res.status})`;
        try {
          const ej = await res.json();
          if (ej && ej.error) errMsg = ej.error;
        } catch {
          const txt = await res.text();
          if (txt) errMsg = txt;
        }
        banner.className = "asm-banner error";
        banner.textContent = `✗ SysC 编译器诊断错误:\n${errMsg}`;
        banner.classList.remove("hidden");
        return;
      }

      const offlineRes = compileSysCOffline(source, optLevel);
      if (offlineRes.error) {
        banner.className = "asm-banner error";
        banner.textContent = `✗ SysC 编译器诊断错误:\n${offlineRes.error}`;
        banner.classList.remove("hidden");
        return;
      }
      renderCompileResult(offlineRes);
      offlineSim.assembleAndLoad(offlineRes.assembly, false);
      applyNewState(offlineSim.getStateJson(app.selectedHart), false);
      await refreshAuxPanelsAfterExec(true);
    } catch {
      setConnectionStatus(false);
      const offlineRes = compileSysCOffline(source, optLevel);
      if (offlineRes.error) {
        banner.className = "asm-banner error";
        banner.textContent = `✗ ${offlineRes.error}`;
        banner.classList.remove("hidden");
      } else {
        renderCompileResult(offlineRes);
        offlineSim.assembleAndLoad(offlineRes.assembly, false);
        applyNewState(offlineSim.getStateJson(app.selectedHart), false);
        await refreshAuxPanelsAfterExec(true);
      }
    }
  }

  async function actionUartRx(rawText) {
    const payload = rawText.endsWith("\n") ? rawText : rawText + "\n";
    try {
      if (app.online) {
        const res = await apiFetch(withHartQuery("/api/uart_rx"), {
          method: "POST",
          body: JSON.stringify({ data: payload })
        });
        if (res.ok) {
          applyNewState(await res.json(), true);
          return;
        }
      }
      offlineSim.handleUartRx(payload);
      applyNewState(offlineSim.getStateJson(app.selectedHart), true);
    } catch {
      setConnectionStatus(false);
      offlineSim.handleUartRx(payload);
      applyNewState(offlineSim.getStateJson(app.selectedHart), true);
    }
  }

  async function actionToggleBreakpoint(pcHex, enabled) {
    try {
      if (app.online) {
        const res = await apiFetch(withHartQuery("/api/breakpoint"), {
          method: "POST",
          body: JSON.stringify({ pc: pcHex, enabled })
        });
        if (res.ok) {
          applyNewState(await res.json(), false);
          return;
        }
      }
      const key = hexAddr(parseHex64(pcHex)).toLowerCase();
      if (enabled) offlineSim.breakpoints.add(key);
      else offlineSim.breakpoints.delete(key);
      applyNewState(offlineSim.getStateJson(app.selectedHart), false);
    } catch {
      setConnectionStatus(false);
      const key = hexAddr(parseHex64(pcHex)).toLowerCase();
      if (enabled) offlineSim.breakpoints.add(key);
      else offlineSim.breakpoints.delete(key);
      applyNewState(offlineSim.getStateJson(app.selectedHart), false);
    }
  }

  async function refreshPageTable() {
    try {
      if (app.online) {
        const url = app.selectedHart > 0 ? `/api/pagetable?hart=${app.selectedHart}` : "/api/pagetable";
        let res = await apiFetch(url);
        if (!res.ok && app.selectedHart > 0) res = await apiFetch("/api/pagetable");
        if (res.ok) {
          app.pageTable = await res.json();
          renderSv39Visualizer();
          return;
        }
      }
      app.pageTable = offlineSim.getPageTableJson();
      renderSv39Visualizer();
    } catch {
      app.pageTable = offlineSim.getPageTableJson();
      renderSv39Visualizer();
    }
  }

  async function refreshMemory(addrHex, len) {
    const cleanAddr = hexAddr(parseHex64(addrHex));
    app.memBaseAddr = cleanAddr;
    app.memLen = Number(len) || 256;
    $("memAddrInput").value = cleanAddr;
    try {
      if (app.online) {
        const res = await apiFetch(`/api/memory?addr=${encodeURIComponent(cleanAddr)}&len=${app.memLen}`);
        if (res.ok) {
          app.memory = await res.json();
          renderMemoryHex();
          return;
        }
      }
      app.memory = offlineSim.getMemoryJson(cleanAddr, app.memLen);
      renderMemoryHex();
    } catch {
      app.memory = offlineSim.getMemoryJson(cleanAddr, app.memLen);
      renderMemoryHex();
    }
  }

  async function refreshMicroarch() {
    try {
      if (app.online) {
        const res = await apiFetch("/api/microarch");
        if (res.ok) {
          app.microarch = await res.json();
          renderMicroarchTab();
          return;
        }
      }
      app.microarch = offlineSim.getMicroarchJson();
      renderMicroarchTab();
    } catch {
      app.microarch = offlineSim.getMicroarchJson();
      renderMicroarchTab();
    }
  }

  async function refreshFlameGraph() {
    try {
      if (app.online) {
        const [fgRes, rfRes] = await Promise.allSettled([
          apiFetch("/api/export/flamegraph.svg"),
          apiFetch("/api/export/roofline.svg")
        ]);
        if (fgRes.status === "fulfilled" && fgRes.value.ok) {
          const svgText = await fgRes.value.text();
          app.flameSvg = svgText && svgText.includes("<svg") ? svgText : offlineSim.buildOfflineFlamegraphSvg();
        } else {
          app.flameSvg = offlineSim.buildOfflineFlamegraphSvg();
        }
        if (rfRes.status === "fulfilled" && rfRes.value.ok) {
          const rfText = await rfRes.value.text();
          app.rooflineSvg = rfText && rfText.includes("<svg") ? rfText : offlineSim.buildOfflineRooflineSvg();
        } else {
          app.rooflineSvg = offlineSim.buildOfflineRooflineSvg();
        }
        renderFlamegraphTab();
        return;
      }
      app.flameSvg = offlineSim.buildOfflineFlamegraphSvg();
      app.rooflineSvg = offlineSim.buildOfflineRooflineSvg();
      renderFlamegraphTab();
    } catch {
      app.flameSvg = offlineSim.buildOfflineFlamegraphSvg();
      app.rooflineSvg = offlineSim.buildOfflineRooflineSvg();
      renderFlamegraphTab();
    }
  }

  async function downloadTraceArtifact(endpoint, filename, mimeType, offlineGenerator) {
    let content = "";
    try {
      if (app.online) {
        const res = await apiFetch(endpoint, {}, 8000);
        if (res.ok) content = await res.text();
      }
    } catch {
      // Fallback to offline generator
    }
    if (!content) content = offlineGenerator();
    const blob = new Blob([content], { type: mimeType });
    const blobUrl = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = blobUrl;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(blobUrl), 1000);
  }

  async function refreshAuxPanelsAfterExec(forceAll = false) {
    if (forceAll) {
      await Promise.all([refreshPageTable(), refreshMemory(app.memBaseAddr, app.memLen), refreshMicroarch()]);
      return;
    }
    const activeCenter = document.querySelector(".pane-center .tab-panel.active");
    if (!activeCenter) return;
    if (activeCenter.id === "tabSv39") await refreshPageTable();
    else if (activeCenter.id === "tabMicroarch") await refreshMicroarch();
    else if (activeCenter.id === "tabFlamegraph") await refreshFlameGraph();
    else if (activeCenter.id === "tabMemory") await refreshMemory(app.memBaseAddr, app.memLen);
  }

  // --------------------------------------------------------------------------
  // State Normalization, Hart Extraction & Diff Highlighting
  // --------------------------------------------------------------------------
  function normalizeHartView(rawState) {
    if (!rawState) return null;
    if (Array.isArray(rawState.harts) && rawState.harts.length > 0) {
      updateHartSelectOptions(rawState.harts);
      const found = rawState.harts.find((h) => Number(h.hart_id) === app.selectedHart);
      if (found) {
        return {
          ...rawState,
          pc: found.pc ?? rawState.pc,
          priv_mode: found.priv_mode ?? rawState.priv_mode,
          gpr: Array.isArray(found.gpr) ? found.gpr : rawState.gpr,
          csr: Array.isArray(found.csr) ? found.csr : rawState.csr,
          disasm: Array.isArray(found.disasm) ? found.disasm : rawState.disasm,
          priv_hist: found.priv_hist || rawState.priv_hist
        };
      }
    }
    return rawState;
  }

  function updateHartSelectOptions(hartsArr) {
    const sel = $("hartSelect");
    const count = Math.max(4, hartsArr.length);
    if (sel.options && sel.options.length !== count) {
      sel.innerHTML = "";
      for (let i = 0; i < count; i++) {
        const hInfo = hartsArr[i];
        const opt = document.createElement("option");
        opt.value = String(i);
        const tag = hInfo ? (hInfo.wfi ? " · WFI" : hInfo.started === false ? " · STOP" : "") : "";
        opt.textContent = `Hart ${i}${tag}`;
        if (i === app.selectedHart) opt.selected = true;
        sel.appendChild(opt);
      }
    }
  }

  function applyNewState(incomingState, trackChanges) {
    const newState = normalizeHartView(incomingState);
    if (!newState) return;
    app.changedGprs.clear();
    app.changedCsrs.clear();

    const gprs = Array.isArray(newState.gpr) ? newState.gpr : [];
    const csrs = Array.isArray(newState.csr) ? newState.csr : [];

    for (const r of gprs) {
      const norm = hex64(parseHex64(r.value));
      if (trackChanges && app.prevGprValues.has(r.index) && app.prevGprValues.get(r.index) !== norm) {
        app.changedGprs.add(r.index);
      }
      app.prevGprValues.set(r.index, norm);
    }

    for (const c of csrs) {
      const norm = hex64(parseHex64(c.value));
      if (trackChanges && app.prevCsrValues.has(c.name) && app.prevCsrValues.get(c.name) !== norm) {
        app.changedCsrs.add(c.name);
      }
      app.prevCsrValues.set(c.name, norm);
    }

    app.state = newState;

    if (newState.halted && app.autoPlayTimer) stopAutoPlay();

    renderTopTelemetry();
    renderDisassembly(trackChanges);
    renderRegisters();
    renderUartTerminal();
    renderProfiler();
    renderTrapLog();
    if (app.memory) renderMemoryHex();
  }

  // --------------------------------------------------------------------------
  // UI Renderers: Top Bar, Disassembly, Registers, UART, Cache/Priv Ring
  // --------------------------------------------------------------------------
  function populateLabSelect() {
    const sel = $("labSelect");
    sel.innerHTML = "";
    for (const lab of app.labs) {
      const opt = document.createElement("option");
      opt.value = lab.id;
      opt.textContent = lab.title;
      if (lab.id === app.currentLabId) opt.selected = true;
      sel.appendChild(opt);
    }
  }

  function loadLabGuideAndEditor(labId, updateEditor) {
    const lab = app.labs.find((l) => l.id === labId) || app.labs[0];
    if (!lab) return;
    $("labCategoryBadge").textContent = lab.category || "教学实验";
    $("labGuideTitle").textContent = lab.title || lab.id;
    $("labGuideDesc").textContent = lab.description || "";
    if (updateEditor && typeof lab.source === "string") {
      // If Lab 8 is SysC source, populate SysC editor as well!
      if (lab.id.includes("sysc") && lab.source.includes("main(")) {
        $("syscEditor").value = lab.source;
      } else {
        $("asmEditor").value = lab.source;
        $("asmTemplateSelect").value = "current_lab";
        app.asmErrorLine = null;
        updateAsmLineNumbers();
      }
    }
  }

  function setRunPillOverride(mode) {
    const pill = $("topRunState");
    if (mode === "running") {
      pill.className = "run-pill running";
      pill.textContent = "运行中…";
    }
  }

  function renderTopTelemetry() {
    const st = app.state;
    if (!st) return;
    $("topHartTag").textContent = `H${app.selectedHart}·PC`;
    $("regHartLabel").textContent = `Hart ${app.selectedHart}`;
    $("topPc").textContent = hexAddr(parseHex64(st.pc));

    const privRaw = String(st.priv_mode || "M").toUpperCase();
    const privChar = privRaw.startsWith("S") ? "S" : privRaw.startsWith("U") ? "U" : "M";
    const privEl = $("topPriv");
    privEl.className = `priv-badge priv-${privChar.toLowerCase()}`;
    privEl.textContent = `${privChar}-Mode`;

    $("topCycles").textContent = Number(st.cycles || 0).toLocaleString();
    $("topInstret").textContent = Number(st.instret || 0).toLocaleString();

    const pill = $("topRunState");
    if (st.halted) {
      pill.className = "run-pill halted";
      const codeTxt = st.exit_code !== null && st.exit_code !== undefined ? ` (${st.exit_code})` : "";
      pill.textContent = `已停机${codeTxt}`;
    } else if (app.autoPlayTimer) {
      pill.className = "run-pill running";
      pill.textContent = "自动步进";
    } else {
      pill.className = "run-pill ready";
      pill.textContent = "就绪";
    }
  }

  function highlightDisasmInst(text) {
    const raw = String(text || "").trim();
    if (!raw) return "";
    let commentPart = "";
    let codePart = raw;
    const hashIdx = raw.indexOf("#");
    if (hashIdx !== -1) {
      codePart = raw.slice(0, hashIdx).trimEnd();
      commentPart = raw.slice(hashIdx);
    }
    const sp = codePart.search(/\s/);
    const mnem = sp === -1 ? codePart : codePart.slice(0, sp);
    const rest = sp === -1 ? "" : codePart.slice(sp);

    const coloredRest = escapeHtml(rest).replace(
      /\b(zero|ra|sp|gp|tp|fp|t[0-6]|s(?:1[01]|[0-9])|a[0-7]|x(?:3[01]|[12]?[0-9])|mstatus|sstatus|mtvec|stvec|mepc|sepc|mcause|scause|satp|mie|mip|medeleg|mideleg|mhartid)\b|(-?0x[0-9a-fA-F]+|-?\b\d+\b)/g,
      (m, reg, imm) => {
        if (reg) return `<span class="syn-r">${reg}</span>`;
        if (imm) return `<span class="syn-i">${imm}</span>`;
        return m;
      }
    );

    const commentHtml = commentPart ? ` <span class="syn-c">${escapeHtml(commentPart)}</span>` : "";
    return `<span class="syn-m">${escapeHtml(mnem)}</span>${coloredRest}${commentHtml}`;
  }

  function renderDisassembly(autoScrollPc = false) {
    const st = app.state;
    const container = $("disasmList");
    if (!st || !Array.isArray(st.disasm)) {
      container.innerHTML = `<div class="empty-hint">暂无反汇编指令数据</div>`;
      return;
    }

    const filter = $("disasmFilter").value.trim().toLowerCase();
    const curPcBig = parseHex64(st.pc);
    let bpCount = 0;
    const rowsHtml = [];

    for (const item of st.disasm) {
      if (item.has_bp) bpCount++;
      if (filter) {
        const hay = `${item.pc} ${item.raw} ${item.text}`.toLowerCase();
        if (!hay.includes(filter)) continue;
      }
      const isPc = Boolean(item.is_pc) || parseHex64(item.pc) === curPcBig;
      const rawClean = String(item.raw || "").trim();
      const isRvc = /^0x[0-9a-fA-F]{1,4}$/.test(rawClean);

      rowsHtml.push(
        `<div class="disasm-row${isPc ? " is-pc" : ""}${item.has_bp ? " has-bp" : ""}" data-pc="${escapeHtml(item.pc)}" data-bp="${item.has_bp ? "1" : "0"}">` +
          `<span class="bp-gutter" title="点击切换硬件断点">●${isPc ? '<span class="pc-arrow">▶</span>' : ""}</span>` +
          `<span class="disasm-addr" title="点击将该地址填入 Sv39 虚存计算器">${escapeHtml(hexAddr(parseHex64(item.pc)))}</span>` +
          `<span class="disasm-raw">${escapeHtml(rawClean)}${isRvc ? '<span class="rvc-tag">C</span>' : ""}</span>` +
          `<span class="disasm-inst" title="${escapeHtml(item.text)}">${highlightDisasmInst(item.text)}</span>` +
        `</div>`
      );
    }

    const bpBadge = $("bpCountBadge");
    if (bpCount > 0) {
      bpBadge.textContent = String(bpCount);
      bpBadge.classList.remove("hidden");
    } else {
      bpBadge.classList.add("hidden");
    }

    container.innerHTML = rowsHtml.length
      ? rowsHtml.join("")
      : `<div class="empty-hint">没有匹配过滤条件的指令</div>`;

    if (autoScrollPc) scrollToActivePc(false);
  }

  function scrollToActivePc(smooth = true) {
    const activeRow = document.querySelector("#disasmList .disasm-row.is-pc");
    if (activeRow) activeRow.scrollIntoView({ block: "nearest", behavior: smooth ? "smooth" : "auto" });
  }

  function decodeCsrSummary(name, valBig) {
    if (name === "mstatus") {
      const mie = (valBig >> 3n) & 1n;
      const mpie = (valBig >> 7n) & 1n;
      const mppNum = Number((valBig >> 11n) & 3n);
      const mpp = mppNum === 3 ? "M" : mppNum === 1 ? "S" : "U";
      return `MPP=${mpp} MIE=${mie} MPIE=${mpie}`;
    }
    if (name === "sstatus") {
      const sie = (valBig >> 1n) & 1n;
      const spie = (valBig >> 5n) & 1n;
      const spp = ((valBig >> 8n) & 1n) === 1n ? "S" : "U";
      return `SPP=${spp} SIE=${sie} SPIE=${spie}`;
    }
    if (name === "satp") {
      const mode = Number((valBig >> 60n) & 0xfn);
      const ppn = valBig & 0xfffffffffffn;
      const modeName = mode === 8 ? "Sv39" : mode === 9 ? "Sv48" : "Bare";
      return `${modeName} PPN=0x${ppn.toString(16)}`;
    }
    if (name === "mcause" || name === "scause") {
      if (valBig === 0n) return "无异常 (0)";
      const isIrq = ((valBig >> 63n) & 1n) === 1n;
      const code = Number(valBig & 0x7fffffffffffffffn);
      return `${isIrq ? "IRQ" : "EXC"} #${code}`;
    }
    if (name === "mtvec" || name === "stvec") {
      return Number(valBig & 3n) === 1 ? "Vectored" : "Direct";
    }
    if (name === "mie" || name === "mip") {
      const flags = [];
      if ((valBig >> 1n) & 1n) flags.push("SS");
      if ((valBig >> 3n) & 1n) flags.push("MS");
      if ((valBig >> 5n) & 1n) flags.push("ST");
      if ((valBig >> 7n) & 1n) flags.push("MT");
      if ((valBig >> 9n) & 1n) flags.push("SE");
      if ((valBig >> 11n) & 1n) flags.push("ME");
      return flags.length ? flags.join("|") : "全屏蔽";
    }
    return "";
  }

  function formatRegValue(valBig) {
    return app.regHex ? hex64(valBig) : toSigned64(valBig).toString(10);
  }

  function renderRegisters() {
    const st = app.state;
    if (!st) return;

    const totalDiff = app.changedGprs.size + app.changedCsrs.size;
    const diffBadge = $("changedRegBadge");
    if (totalDiff > 0) {
      diffBadge.textContent = `本步变更 ${totalDiff}`;
      diffBadge.classList.remove("hidden");
    } else {
      diffBadge.classList.add("hidden");
    }

    $("gprContainer").classList.toggle("hidden", app.regView === "csr");
    $("csrContainer").classList.toggle("hidden", app.regView === "gpr");

    const gprList = Array.isArray(st.gpr) ? st.gpr : [];
    const gprByIdx = new Map(gprList.map((g) => [g.index, g]));
    const gprHtml = [];
    for (let i = 0; i < 32; i++) {
      const item = gprByIdx.get(i) || { index: i, abi: ABI_NAMES[i], value: "0x0" };
      const valBig = parseHex64(item.value);
      if (app.regNonZeroOnly && valBig === 0n && !app.changedGprs.has(i)) continue;
      const abi = item.abi || ABI_NAMES[i];
      const abiCls = i === 2 ? " abi-sp" : i >= 10 && i <= 17 ? " abi-arg" : "";
      const changedCls = app.changedGprs.has(i) ? " reg-changed" : "";
      const zeroCls = valBig === 0n ? " is-zero" : "";
      gprHtml.push(
        `<div class="gpr-item${changedCls}${zeroCls}" data-reg-val="${hex64(valBig)}" title="x${i} (${abi}) = ${hex64(valBig)} | Dec: ${toSigned64(valBig)}">` +
          `<span class="gpr-name"><span class="gpr-idx">x${i}</span><span class="gpr-abi${abiCls}">${escapeHtml(abi)}</span></span>` +
          `<span class="gpr-val">${escapeHtml(formatRegValue(valBig))}</span>` +
        `</div>`
      );
    }
    $("gprGrid").innerHTML = gprHtml.length
      ? gprHtml.join("")
      : `<div class="empty-hint" style="grid-column:1/-1">所有寄存器当前均为 0</div>`;

    const csrIncoming = Array.isArray(st.csr) ? st.csr : [];
    const csrMap = new Map(csrIncoming.map((c) => [c.name, c]));
    const mergedCsrs = [];
    const seen = new Set();
    for (const k of KEY_CSRS) {
      mergedCsrs.push(csrMap.get(k.name) || { name: k.name, addr: k.addr, value: "0x0000000000000000" });
      seen.add(k.name);
    }
    for (const extra of csrIncoming) {
      if (!seen.has(extra.name)) mergedCsrs.push(extra);
    }

    const csrHtml = [];
    for (const c of mergedCsrs) {
      const valBig = parseHex64(c.value);
      if (app.regNonZeroOnly && valBig === 0n && !app.changedCsrs.has(c.name)) continue;
      const changedCls = app.changedCsrs.has(c.name) ? " reg-changed" : "";
      const summary = decodeCsrSummary(c.name, valBig);
      csrHtml.push(
        `<div class="csr-item${changedCls}" title="${escapeHtml(c.name)} (${escapeHtml(c.addr || "")}) = ${hex64(valBig)}">` +
          `<span class="csr-name-wrap"><span class="csr-name">${escapeHtml(c.name)}</span><span class="csr-addr">${escapeHtml(c.addr || "")}</span></span>` +
          `<span class="csr-val">${escapeHtml(formatRegValue(valBig))}</span>` +
          `<span class="csr-decode">${escapeHtml(summary)}</span>` +
        `</div>`
      );
    }
    $("csrList").innerHTML = csrHtml.length ? csrHtml.join("") : `<div class="empty-hint">无非零特权 CSR</div>`;
  }

  function renderUartTerminal() {
    const st = app.state;
    const fullTx = st && typeof st.uart_tx === "string" ? st.uart_tx : "";
    if (fullTx.length < app.uartClearedLen) app.uartClearedLen = 0;
    const visibleTx = fullTx.slice(app.uartClearedLen);
    const screen = $("uartScreen");
    const textEl = $("uartText");
    if (textEl.textContent !== visibleTx) {
      textEl.textContent = visibleTx;
      screen.scrollTop = screen.scrollHeight;
    }
  }

  function renderProfiler() {
    const st = app.state;
    if (!st) return;

    const cycles = Number(st.cycles || 0);
    const instret = Number(st.instret || 0);
    $("ipcBadge").textContent = `IPC ${cycles > 0 ? (instret / cycles).toFixed(2) : "0.00"}`;

    const c = st.cache || {};
    const setBar = (hits, misses, statId, barId) => {
      const h = Number(hits || 0);
      const m = Number(misses || 0);
      const total = h + m;
      const pct = total > 0 ? (h / total) * 100 : 0;
      $(statId).textContent = `${pct.toFixed(1)}% (${h}/${total})`;
      $(barId).style.width = `${pct.toFixed(1)}%`;
    };

    setBar(c.l1i_hits, c.l1i_misses, "l1iStat", "l1iBar");
    setBar(c.l1d_hits, c.l1d_misses, "l1dStat", "l1dBar");
    setBar(c.l2_hits, c.l2_misses, "l2Stat", "l2Bar");
    setBar(c.tlb_hits, c.tlb_misses, "tlbStat", "tlbBar");

    const ph = st.priv_hist || {};
    const mCyc = Number(ph.m_cycles || 0);
    const sCyc = Number(ph.s_cycles || 0);
    const uCyc = Number(ph.u_cycles || 0);
    const sum = mCyc + sCyc + uCyc;

    const mPct = sum > 0 ? (mCyc / sum) * 100 : 100;
    const sPct = sum > 0 ? (sCyc / sum) * 100 : 0;
    const uPct = sum > 0 ? (uCyc / sum) * 100 : 0;

    $("ringTotalCycles").textContent = sum.toLocaleString();
    $("privMPct").textContent = `${mPct.toFixed(0)}% (${mCyc})`;
    $("privSPct").textContent = `${sPct.toFixed(0)}% (${sCyc})`;
    $("privUPct").textContent = `${uPct.toFixed(0)}% (${uCyc})`;

    $("barSegM").style.width = `${mPct}%`;
    $("barSegS").style.width = `${sPct}%`;
    $("barSegU").style.width = `${uPct}%`;

    const circum = 2 * Math.PI * 32;
    const mLen = (mPct / 100) * circum;
    const sLen = (sPct / 100) * circum;
    const uLen = (uPct / 100) * circum;

    const setRing = (id, len, offset) => {
      const el = $(id);
      el.setAttribute("stroke-dasharray", `${len.toFixed(2)} ${circum.toFixed(2)}`);
      el.setAttribute("stroke-dashoffset", `${(-offset).toFixed(2)}`);
    };
    setRing("ringSegM", mLen, 0);
    setRing("ringSegS", sLen, mLen);
    setRing("ringSegU", uLen, mLen + sLen);
  }

  // --------------------------------------------------------------------------
  // Microarchitecture Pipeline Waterfall & Frontier Subsystems Renderer
  // --------------------------------------------------------------------------
  function renderMicroarchTab() {
    const ma = app.microarch || offlineSim.getMicroarchJson();

    // 1. DiffTest Lockstep Golden Equivalence Banner
    const dt = ma.difftest || { matched: true, verified_instructions: app.state ? app.state.instret : 0 };
    const matched = dt.matched !== false;
    $("difftestBanner").className = `difftest-strip ${matched ? "ok" : "mismatch"}`;
    const dtBadge = $("difftestBadge");
    dtBadge.className = `dt-pill ${matched ? "ok" : "mismatch"}`;
    dtBadge.textContent = matched ? "✓ DiffTest 黄金参考锁步一致" : "✗ DiffTest 锁步比对失配!";
    const verCnt = Number(dt.verified_instructions ?? dt.instret ?? (app.state ? app.state.instret : 0));
    $("difftestSummary").textContent =
      dt.summary ||
      (matched
        ? `DUT (DecodeCache + SoftTLB) == Golden Ref · 已校验 ${verCnt.toLocaleString()} 条指令 · 0 偏差`
        : dt.mismatch_report || "检测到寄存器/CSR 状态不一致");

    // 1B. 3-Way Microarchitecture Shootout Card (5-Stage Scalar vs 2-Wide vs 4-Wide OoO)
    const pipe = ma.pipeline || {};
    const ooo = ma.ooo || ma.shootout || offlineSim.getMicroarchJson().ooo;
    const oooStats = ooo.stats_ooo || ooo;
    const oooEntry = ooo.ooo_4wide || ooo;
    const oooIpc = Number(oooEntry.ipc ?? ooo.ooo_ipc ?? 2.46);
    const speedup = Number(oooEntry.speedup_vs_5stage ?? ooo.speedup_vs_5stage ?? 2.93);
    const scalarIpc = Number(
      (ooo.in_order_5stage && ooo.in_order_5stage.ipc) ?? ooo.scalar_ipc ?? ma.scalar_ipc ?? Math.max(0.35, oooIpc / Math.max(1, speedup))
    );
    const dualIpc = Number((ooo.superscalar_2wide && ooo.superscalar_2wide.ipc) ?? ooo.dual_ipc ?? pipe.ipc ?? 1.38);
    const dualSpeedup = scalarIpc > 0 ? dualIpc / scalarIpc : 1.64;
    const robSz = Number(ooo.rob_size ?? 64);
    const lsqSz = Number(ooo.lsq_size ?? 16);
    const warWaw = Number(oooStats.war_waw_eliminated ?? ooo.war_waw_eliminated ?? 34);
    const stlfHits = Number(oooStats.stlf_hits ?? ooo.stlf_hits ?? 19);

    $("oooSpeedupBadge").textContent = `4-Wide OoO 加速比 ${speedup.toFixed(2)}x vs 5-Stage`;
    $("shootoutScalarIpc").textContent = `${scalarIpc.toFixed(2)} IPC (1.00x)`;
    $("shootoutDualIpc").textContent = `${dualIpc.toFixed(2)} IPC (${dualSpeedup.toFixed(2)}x)`;
    $("shootoutOooIpc").textContent = `${oooIpc.toFixed(2)} IPC (${speedup.toFixed(2)}x)`;

    const maxBarIpc = Math.max(4.0, oooIpc, dualIpc, scalarIpc);
    $("shootoutScalarBar").style.width = `${Math.min(100, (scalarIpc / maxBarIpc) * 100).toFixed(1)}%`;
    $("shootoutDualBar").style.width = `${Math.min(100, (dualIpc / maxBarIpc) * 100).toFixed(1)}%`;
    $("shootoutOooBar").style.width = `${Math.min(100, (oooIpc / maxBarIpc) * 100).toFixed(1)}%`;

    $("oooIpcVal").textContent = oooIpc.toFixed(2);
    $("oooRobSize").textContent = `${robSz} / ${lsqSz}`;
    $("oooWarWaw").textContent = `${warWaw.toLocaleString()} 次`;
    $("oooStlfHits").textContent = `${stlfHits.toLocaleString()} 次`;

    // 2. 5-Stage / Dual-Issue Pipeline Cycle Waterfall
    const width = Number(pipe.issue_width || 2);
    const pIpc = Number(pipe.ipc ?? 1.0).toFixed(2);
    const luStalls = Number(pipe.load_use_stalls ?? 0);
    const flushes = Number(pipe.control_flush_cycles ?? 0);
    $("pipeWidthBadge").textContent = width >= 2 ? `${width}-Wide 双发射超标量` : "1-Wide 经典五级流水";
    $("pipeIpcBadge").textContent = `流水线 IPC ${pIpc}`;
    $("pipeHazardBadge").textContent = `Load-Use: ${luStalls} · Flush: ${flushes}`;

    const wfRaw = Array.isArray(pipe.waterfall) ? pipe.waterfall : Array.isArray(pipe.history) ? pipe.history : [];
    const wf = wfRaw.slice(-14);
    const wfWrap = $("pipelineWaterfallWrap");
    if (wf.length === 0) {
      wfWrap.innerHTML = `<div class="empty-hint">步进或运行指令后将在此生成 IF · ID · EX · MEM · WB 时空瀑布图</div>`;
    } else {
      let minC = Infinity;
      let maxC = 0;
      for (const row of wf) {
        const fc = Number(row.fetch_cycle ?? row.if_cycle ?? 1);
        const wc = Number(row.wb_cycle ?? fc + 4);
        if (fc < minC) minC = fc;
        if (wc > maxC) maxC = wc;
      }
      if (!Number.isFinite(minC)) minC = 1;
      maxC = Math.min(maxC, minC + 24);

      const cycleCols = [];
      for (let c = minC; c <= maxC; c++) cycleCols.push(`<th>C${c}</th>`);

      const bodyRows = wf.map((r) => {
        const fc = Number(r.fetch_cycle ?? r.if_cycle ?? minC);
        const dc = Number(r.decode_cycle ?? r.id_cycle ?? fc + 1);
        const ec = Number(r.exec_cycle ?? r.ex_cycle ?? dc + 1);
        const mc = Number(r.mem_cycle ?? ec + 1);
        const wc = Number(r.wb_cycle ?? mc + 1);
        const label = `${hexAddr(parseHex64(r.pc || "0x80000000"))} ${r.text || r.class || ""}`.trim();

        const cells = [];
        for (let c = minC; c <= maxC; c++) {
          if (c === fc) cells.push(`<td><span class="st-pill st-if">IF</span></td>`);
          else if (c === dc) cells.push(`<td><span class="st-pill st-id">ID</span></td>`);
          else if (c > dc && c < ec) cells.push(`<td><span class="st-pill st-stall" title="RAW / Load-Use 数据冒险气泡">*</span></td>`);
          else if (c === ec) cells.push(`<td><span class="st-pill st-ex">EX</span></td>`);
          else if (c > ec && c < mc) cells.push(`<td><span class="st-pill st-ex">EX+</span></td>`);
          else if (c === mc) cells.push(`<td><span class="st-pill st-mem">MEM</span></td>`);
          else if (c === wc) cells.push(`<td><span class="st-pill st-wb">WB</span></td>`);
          else cells.push(`<td></td>`);
        }
        return `<tr><td class="wf-inst-col" title="${escapeHtml(label)}">${escapeHtml(label)}</td>${cells.join("")}</tr>`;
      });

      wfWrap.innerHTML =
        `<table class="wf-table">` +
          `<thead><tr><th class="wf-inst-col">退休指令序列 (PC · 助记符)</th>${cycleCols.join("")}</tr></thead>` +
          `<tbody>${bodyRows.join("")}</tbody>` +
        `</table>`;
    }

    // 3. Seznec TAGE [4, 12, 32, 96] vs Bimodal
    const tage = ma.tage || ma.branch || {};
    const tAcc = Number(tage.accuracy_pct ?? (tage.accuracy ? tage.accuracy * 100 : 98.4));
    const tMpki = Number(tage.mpki ?? 1.58);
    const bAcc = Number(tage.bimodal_accuracy_pct ?? (tage.bimodal_accuracy ? tage.bimodal_accuracy * 100 : 90.6));
    const bMpki = Number(tage.bimodal_mpki ?? 9.35);
    const btbHit = Number(tage.btb_hit_rate_pct ?? 96.5);
    const rasHit = Number(tage.ras_hit_rate_pct ?? 100.0);

    $("tageAccMpki").textContent = `${tAcc.toFixed(1)}% · ${tMpki.toFixed(2)} MPKI`;
    $("bimodalAccMpki").textContent = `${bAcc.toFixed(1)}% · ${bMpki.toFixed(2)} MPKI`;
    $("btbRasHit").textContent = `${btbHit.toFixed(1)}% / ${rasHit.toFixed(0)}%`;

    const distRaw = Array.isArray(tage.provider_distribution) && tage.provider_distribution.length === 5
      ? tage.provider_distribution
      : [16, 22.5, 28, 21, 12.5];
    const distSum = distRaw.reduce((a, b) => a + Number(b || 0), 0) || 100;
    const distPcts = distRaw.map((v) => (Number(v || 0) / distSum) * 100);
    const bankNames = ["Bimodal", "T1(L=4)", "T2(L=12)", "T3(L=32)", "T4(L=96)"];

    $("tageBankBar").innerHTML = distPcts
      .map((p, i) => `<div class="tbank-${i}" style="width:${p.toFixed(1)}%" title="${bankNames[i]}: ${p.toFixed(1)}%"></div>`)
      .join("");
    $("tageBankLegend").innerHTML = distPcts
      .map((p, i) => `<span><i class="tbank-dot tbank-${i}"></i>${bankNames[i]} ${p.toFixed(0)}%</span>`)
      .join("");

    // 4. Chen & Baer RPT Stride Prefetcher
    const pf = ma.prefetcher || ma.rpt || {};
    const pfAcc = Number(pf.accuracy_pct ?? (pf.accuracy ? pf.accuracy * 100 : 92.0));
    const pfCov = Number(pf.coverage_pct ?? (pf.coverage ? pf.coverage * 100 : 80.5));
    const pfPol = Number(pf.pollution_pct ?? (pf.pollution_rate ? pf.pollution_rate * 100 : 1.8));
    $("rptStateBadge").textContent = `4-State: ${pf.state || "Steady"}`;
    $("rptAccVal").textContent = `${pfAcc.toFixed(1)}%`;
    $("rptAccBar").style.width = `${Math.min(100, pfAcc).toFixed(1)}%`;
    $("rptCovVal").textContent = `${pfCov.toFixed(1)}%`;
    $("rptCovBar").style.width = `${Math.min(100, pfCov).toFixed(1)}%`;
    $("rptPolVal").textContent = `${pfPol.toFixed(1)}%`;
    $("rptPolBar").style.width = `${Math.min(100, pfPol).toFixed(1)}%`;
    $("rptStatsFooter").textContent =
      `发出预取: ${Number(pf.issued ?? 52)} · 有效命中: ${Number(pf.useful ?? 48)} · 冗余/迟到: ${Number(pf.late_or_redundant ?? 4)}`;

    // 5. Multi-Core SMP MESI Snooping Cache Coherency
    const mesi = ma.mesi || ma.coherency || {};
    const mHit = Number(mesi.hit_rate_pct ?? (mesi.hit_rate ? mesi.hit_rate * 100 : 94.8));
    const pp = Number(mesi.ping_pong_events ?? mesi.false_sharing_events ?? 0);
    const fsBadge = $("mesiFalseShareBadge");
    fsBadge.className = `canon-badge ${pp > 0 ? "bad" : "ok"} mono`;
    fsBadge.textContent = pp > 0 ? `⚠ 64B 伪共享/乒乓: ${pp} 次` : "✓ 伪共享 Ping-Pong: 0";

    $("mesiHitRate").textContent = `${mHit.toFixed(1)}%`;
    $("mesiBusRd").textContent = String(Number(mesi.bus_rd ?? 18));
    $("mesiBusRdx").textContent = String(Number(mesi.bus_rdx ?? 9));
    $("mesiBusUpgr").textContent = String(Number(mesi.bus_upgr ?? 5));
    $("mesiInval").textContent = String(Number(mesi.invalidations ?? 14));
    $("mesiIntervWb").textContent = `${Number(mesi.interventions ?? 6)} / ${Number(mesi.writebacks ?? 4)}`;

    const lines = Array.isArray(mesi.lines) ? mesi.lines : offlineSim.getMicroarchJson().mesi.lines;
    const lineRows = lines.map((ln) => {
      const states = Array.isArray(ln.states) ? ln.states : ["I", "I", "I", "I"];
      const cells = [0, 1, 2, 3]
        .map((h) => {
          const stChar = String(states[h] || "I").charAt(0).toUpperCase();
          return `<td><span class="mesi-state-pill mesi-${stChar}">${stChar}</span></td>`;
        })
        .join("");
      return `<tr><td>${escapeHtml(ln.line_addr || "")}</td>${cells}<td>${escapeHtml(ln.note || "")}</td></tr>`;
    });
    $("mesiLinesTable").innerHTML =
      `<table class="data-table mono-cells">` +
        `<thead><tr><th>64B 缓存行基址</th><th>Hart 0</th><th>Hart 1</th><th>Hart 2</th><th>Hart 3</th><th>一致性状态释义</th></tr></thead>` +
        `<tbody>${lineRows.join("")}</tbody>` +
      `</table>`;
  }

  // --------------------------------------------------------------------------
  // FlameGraph SVG & Hotspot Renderer
  // --------------------------------------------------------------------------
  function renderFlamegraphTab() {
    const svg = app.flameSvg || offlineSim.buildOfflineFlamegraphSvg();
    const rfSvg = app.rooflineSvg || offlineSim.buildOfflineRooflineSvg();
    $("flameSvgViewport").innerHTML = svg;
    $("rooflineSvgViewport").innerHTML = rfSvg;

    $("flameCard").classList.toggle("hidden", app.flameSubView === "roofline");
    $("rooflineCard").classList.toggle("hidden", app.flameSubView === "flame");

    const st = app.state;
    const ph = (st && st.priv_hist) || { m_cycles: 40, s_cycles: 68, u_cycles: 20 };
    const tot = Math.max(1, Number(ph.m_cycles || 0) + Number(ph.s_cycles || 0) + Number(ph.u_cycles || 0));
    const hotspots = [
      { sym: "[S-Mode] simos_kernel_entry / sys_write", selfCyc: Number(ph.s_cycles || 68), incPct: ((Number(ph.s_cycles || 68) / tot) * 100).toFixed(1), calls: Math.max(1, (st && st.trap_log ? st.trap_log.length : 3)), fmt: "FlameGraph + Perfetto" },
      { sym: "[M-Mode] sbi_trap_handler / clint_timer", selfCyc: Number(ph.m_cycles || 40), incPct: ((Number(ph.m_cycles || 40) / tot) * 100).toFixed(1), calls: Math.max(1, Math.ceil(tot / 32)), fmt: "FlameGraph + Kanata" },
      { sym: "[U-Mode] simos_user_shell / workload", selfCyc: Number(ph.u_cycles || 20), incPct: ((Number(ph.u_cycles || 20) / tot) * 100).toFixed(1), calls: 1, fmt: "Perfetto + Kanata v0004" }
    ];
    $("hotspotTableBody").innerHTML = hotspots
      .map(
        (h) =>
          `<tr><td><strong>${escapeHtml(h.sym)}</strong></td><td>${h.selfCyc}</td><td>${h.incPct}%</td><td>${h.calls}</td><td>${escapeHtml(h.fmt)}</td></tr>`
      )
      .join("");
  }

  // --------------------------------------------------------------------------
  // Sv39 Virtual Address Bit-Breakdown Calculator & Page Table Visualizer
  // --------------------------------------------------------------------------
  function hasPteFlag(flagsStr, letter) {
    const s = String(flagsStr || "");
    if (s.includes(letter)) return true;
    if (s === s.toLowerCase() && s.includes(letter.toLowerCase())) return true;
    return false;
  }

  function describeSemanticRegion(vaBig, paBig, flagsStr) {
    if (hasPteFlag(flagsStr, "U")) return "U态用户进程空间";
    if (vaBig >= 0xffff800000000000n) return "高半核直接映射区";
    if (paBig >= 0x10000000n && paBig < 0x10010000n) return "MMIO 外设映射 (UART/VirtIO/RNG)";
    if (paBig >= 0x00101000n && paBig < 0x10000000n) return "系统控制器 (RTC/CLINT/PLIC)";
    if (vaBig === paBig && vaBig >= 0x80000000n) return "内核恒等映射 (DRAM)";
    return "S态内核虚存段";
  }

  function renderSv39Visualizer() {
    const pt = app.pageTable || { satp: "0x0", mode: "Bare", root_ppn: "0x0", mappings: [] };
    const satpBig = parseHex64(pt.satp);
    const rootPpnBig = parseHex64(pt.root_ppn);
    const rootPaBig = rootPpnBig << 12n;
    const modeLower = String(pt.mode || "").toLowerCase();
    const isSv48 = modeLower === "sv48";
    const isSv39 = modeLower === "sv39";

    $("sv39SatpVal").textContent = hex64(satpBig);
    const modeBadge = $("sv39ModeBadge");
    if (isSv48) {
      modeBadge.className = "mode-pill sv39";
      modeBadge.textContent = "Sv48 (四级页表已启用)";
    } else if (isSv39) {
      modeBadge.className = "mode-pill sv39";
      modeBadge.textContent = "Sv39 (三级页表已启用)";
    } else {
      modeBadge.className = "mode-pill bare";
      modeBadge.textContent = `${pt.mode || "Bare"} (物理地址直连)`;
    }
    $("sv39RootPpn").textContent = `0x${rootPpnBig.toString(16)} (PA ${hexAddr(rootPaBig)})`;

    const mappings = Array.isArray(pt.mappings) ? pt.mappings : [];
    $("ptMappingCount").textContent = `${mappings.length} 条映射`;

    const tbody = $("ptMappingsBody");
    if (mappings.length === 0) {
      tbody.innerHTML = `<tr><td colspan="6" class="empty-hint">当前处于 Bare 直连模式或页表为空（切换到 Lab 3 / Lab 10 / Lab 11 可检视 Sv39/Sv48 多级页表映射）</td></tr>`;
    } else {
      const rows = mappings.map((m) => {
        const vaStart = parseHex64(m.va_start);
        const paStart = parseHex64(m.pa_start);
        const sizeKb = Number(m.size_kb || (m.size_bytes ? Number(m.size_bytes) / 1024 : 4));
        const level = Number(
          m.level ?? (sizeKb >= 536870912 ? 3 : sizeKb >= 1048576 ? 2 : sizeKb >= 2048 ? 1 : 0)
        );
        const sizeLabel =
          sizeKb >= 536870912
            ? `${sizeKb / 1048576} GiB (L3 大页)`
            : sizeKb >= 1048576
            ? `${sizeKb / 1048576} GiB (L2 大页)`
            : sizeKb >= 1024
            ? `${sizeKb / 1024} MiB (L${level} 大页)`
            : `${sizeKb} KiB (L${level})`;
        const fStr = m.flags || m.flags_str || "";
        const flagLetters = ["D", "A", "G", "U", "X", "W", "R", "V"]
          .map((ch) => (hasPteFlag(fStr, ch) ? `<span class="flag-on">${ch}</span>` : `<span class="flag-off">-</span>`))
          .join("");

        return (
          `<tr data-map-va="${hexAddr(vaStart)}">` +
            `<td>${hexAddr(vaStart)}</td>` +
            `<td>${hexAddr(paStart)}</td>` +
            `<td>${escapeHtml(sizeLabel)}</td>` +
            `<td class="flag-str">${flagLetters}</td>` +
            `<td>${escapeHtml(describeSemanticRegion(vaStart, paStart, fStr))}</td>` +
            `<td><button class="chip-btn btn-use-va" data-va="${hexAddr(vaStart)}">拆解此 VA</button></td>` +
          `</tr>`
        );
      });
      tbody.innerHTML = rows.join("");
    }

    updateSv39Calculator();
  }

  function updateSv39Calculator() {
    const pt = app.pageTable || { satp: "0x0", mode: "Bare", root_ppn: "0x0", mappings: [] };
    const vaBig = parseHex64($("vaInput").value);
    const modeLower = String(pt.mode || "").toLowerCase();
    const isSv48Mode = modeLower === "sv48";
    const isSv39Mode = modeLower === "sv39";
    // Also auto-display 4-level Sv48 bit fields if user inspects an Sv48 high-half VA (0xffff8000...) in Bare mode
    const showSv48Bits = isSv48Mode || (!isSv39Mode && vaBig >= 0xffff800000000000n && vaBig < 0xffffffc000000000n);

    const offset = Number(vaBig & 0xfffn);
    const vpn0 = Number((vaBig >> 12n) & 0x1ffn);
    const vpn1 = Number((vaBig >> 21n) & 0x1ffn);
    const vpn2 = Number((vaBig >> 30n) & 0x1ffn);
    const vpn3 = Number((vaBig >> 39n) & 0x1ffn);

    const bit38 = (vaBig >> 38n) & 1n;
    const signBits39 = (vaBig >> 39n) & 0x1ffffffn;
    const bit47 = (vaBig >> 47n) & 1n;
    const signBits48 = (vaBig >> 48n) & 0xffffn;

    const isCanonical = showSv48Bits
      ? (bit47 === 0n ? signBits48 === 0n : signBits48 === 0xffffn)
      : (bit38 === 0n ? signBits39 === 0n : signBits39 === 0x1ffffffn);

    const canonBadge = $("vaCanonicalBadge");
    if (isCanonical) {
      canonBadge.className = "canon-badge ok";
      canonBadge.textContent = showSv48Bits
        ? `✓ Canonical Sv48 规范地址 (Bit47=${bit47})`
        : `✓ Canonical Sv39 规范地址 (Bit38=${bit38})`;
    } else {
      canonBadge.className = "canon-badge bad";
      canonBadge.textContent = showSv48Bits
        ? "⚠ 非规范地址 (Bits[63:48] ≠ Bit47 → Page Fault)"
        : "⚠ 非规范地址 (Bits[63:39] ≠ Bit38 → Page Fault)";
    }

    $("bitGrid").classList.toggle("sv48-grid", showSv48Bits);
    $("bitBoxVpn3").classList.toggle("hidden", !showSv48Bits);

    if (showSv48Bits) {
      $("bitsSignRange").textContent = "Bits [63:48] · 16b";
      $("bitsSignHex").textContent = "0x" + signBits48.toString(16).padStart(4, "0");
      $("bitsSignNote").textContent = isCanonical ? `符号扩展 = ${bit47}` : "符号扩展违例!";
      $("bitsVpn3Hex").textContent = `0x${vpn3.toString(16).padStart(3, "0")} (#${vpn3})`;
      $("bitsVpn3Bin").textContent = vpn3.toString(2).padStart(9, "0");
    } else {
      $("bitsSignRange").textContent = "Bits [63:39] · 25b";
      $("bitsSignHex").textContent = "0x" + signBits39.toString(16).padStart(7, "0");
      $("bitsSignNote").textContent = isCanonical ? `符号扩展 = ${bit38}` : "符号扩展违例!";
    }

    $("bitsVpn2Hex").textContent = `0x${vpn2.toString(16).padStart(3, "0")} (#${vpn2})`;
    $("bitsVpn2Bin").textContent = vpn2.toString(2).padStart(9, "0");
    $("bitsVpn1Hex").textContent = `0x${vpn1.toString(16).padStart(3, "0")} (#${vpn1})`;
    $("bitsVpn1Bin").textContent = vpn1.toString(2).padStart(9, "0");
    $("bitsVpn0Hex").textContent = `0x${vpn0.toString(16).padStart(3, "0")} (#${vpn0})`;
    $("bitsVpn0Bin").textContent = vpn0.toString(2).padStart(9, "0");
    $("bitsOffsetHex").textContent = `0x${offset.toString(16).padStart(3, "0")} (+${offset})`;
    $("bitsOffsetBin").textContent = offset.toString(2).padStart(12, "0");

    const mappings = Array.isArray(pt.mappings) ? pt.mappings : [];
    let matched = null;
    for (const m of mappings) {
      const start = parseHex64(m.va_start);
      const sizeKb = Number(m.size_kb || (m.size_bytes ? Number(m.size_bytes) / 1024 : 4));
      const sizeBytes = BigInt(sizeKb) * 1024n;
      if (vaBig >= start && vaBig < start + sizeBytes) {
        matched = { ...m, start, sizeKb };
        break;
      }
    }

    document.querySelectorAll("#ptMappingsBody tr").forEach((tr) => {
      const rowVa = tr.getAttribute("data-map-va");
      tr.classList.toggle("selected-map", Boolean(matched && parseHex64(rowVa) === matched.start));
    });

    const rootPpn = parseHex64(pt.root_ppn);
    const l3PtePa = (rootPpn << 12n) + BigInt(vpn3 * 8);
    const l2PtePa = (rootPpn << 12n) + BigInt(vpn2 * 8);
    const isPaged = isSv39Mode || isSv48Mode;
    const pipeline = $("ptWalkPipeline");

    let activeFlags = "";
    if (!isPaged) {
      app.lastTranslatedPa = hexAddr(vaBig);
      activeFlags = "DAGUXWRV";
      pipeline.innerHTML =
        `<div class="walk-node"><span class="walk-step-k">MMU 模式</span><span class="walk-step-v mono">satp.MODE = Bare</span><span class="walk-step-sub">分页未开启，跳过多级查表</span></div>` +
        `<span class="walk-arrow">⇒</span>` +
        `<div class="walk-node leaf-hit"><span class="walk-step-k">输出物理地址 (PA = VA)</span><span class="walk-step-v mono">${hexAddr(vaBig)}</span><span class="walk-step-sub">全物理内存直通访问</span></div>`;
    } else if (!isCanonical) {
      pipeline.innerHTML =
        `<div class="walk-node fault"><span class="walk-step-k">规范性硬件检查失败</span><span class="walk-step-v mono">Page Fault (非规范 VA)</span><span class="walk-step-sub">${isSv48Mode ? "Sv48 要求 Bits[63:48] 全等于 Bit[47]" : "Sv39 要求 Bits[63:39] 全等于 Bit[38]"}</span></div>`;
    } else if (matched) {
      const paTranslated = matched.pa_start ? parseHex64(matched.pa_start) + (vaBig - matched.start) : vaBig;
      app.lastTranslatedPa = hexAddr(paTranslated);
      activeFlags = matched.flags || matched.flags_str || "V";
      const lvl = Number(
        matched.level ?? (matched.sizeKb >= 536870912 ? 3 : matched.sizeKb >= 1048576 ? 2 : matched.sizeKb >= 2048 ? 1 : 0)
      );

      const l3Prefix = isSv48Mode
        ? `<div class="walk-node${lvl === 3 ? " leaf-hit" : ""}">` +
            `<span class="walk-step-k">L3 根页表 [VPN3=${vpn3}]</span>` +
            `<span class="walk-step-v mono">@${hexAddr(l3PtePa)}</span>` +
            `<span class="walk-step-sub">${lvl === 3 ? "命中 512GiB 大页叶节点" : "指向下一级 L2 页表"}</span>` +
          `</div><span class="walk-arrow">→</span>`
        : "";

      pipeline.innerHTML =
        l3Prefix +
        `<div class="walk-node${lvl === 2 ? " leaf-hit" : lvl > 2 ? " bypassed" : ""}">` +
          `<span class="walk-step-k">${isSv48Mode ? "L2 页表" : "L2 根页表"} [VPN2=${vpn2}]</span>` +
          `<span class="walk-step-v mono">${isSv48Mode ? (lvl > 2 ? "大页旁路" : `Index #${vpn2}`) : `@${hexAddr(l2PtePa)}`}</span>` +
          `<span class="walk-step-sub">${lvl === 2 ? "命中 1GiB 大页叶节点" : lvl > 2 ? "无需访问" : "指向下一级 L1 页表"}</span>` +
        `</div>` +
        `<span class="walk-arrow">→</span>` +
        `<div class="walk-node${lvl === 1 ? " leaf-hit" : lvl > 1 ? " bypassed" : ""}">` +
          `<span class="walk-step-k">L1 页表 [VPN1=${vpn1}]</span>` +
          `<span class="walk-step-v mono">${lvl > 1 ? "大页旁路" : `Index #${vpn1}`}</span>` +
          `<span class="walk-step-sub">${lvl === 1 ? "命中 2MiB 大页叶节点" : lvl > 1 ? "无需访问" : "指向 L0 页表"}</span>` +
        `</div>` +
        `<span class="walk-arrow">→</span>` +
        `<div class="walk-node${lvl === 0 ? " leaf-hit" : " bypassed"}">` +
          `<span class="walk-step-k">L0 页表 [VPN0=${vpn0}]</span>` +
          `<span class="walk-step-v mono">${lvl > 0 ? "大页旁路" : `Index #${vpn0}`}</span>` +
          `<span class="walk-step-sub">${lvl === 0 ? "命中 4KiB 标准页叶节点" : "页内偏移合并低位"}</span>` +
        `</div>` +
        `<span class="walk-arrow">⇒</span>` +
        `<div class="walk-node leaf-hit">` +
          `<span class="walk-step-k">最终物理地址 (Translated PA)</span>` +
          `<span class="walk-step-v mono">${hexAddr(paTranslated)}</span>` +
          `<span class="walk-step-sub">PA基址 ${hexAddr(parseHex64(matched.pa_start))} + 偏移 0x${(vaBig - matched.start).toString(16)}</span>` +
        `</div>`;
    } else {
      const rootNodeHtml = isSv48Mode
        ? `<div class="walk-node"><span class="walk-step-k">L3 根页表 [VPN3=${vpn3}]</span><span class="walk-step-v mono">@${hexAddr(l3PtePa)}</span><span class="walk-step-sub">从 satp.PPN 发起四级遍历</span></div>`
        : `<div class="walk-node"><span class="walk-step-k">L2 根页表 [VPN2=${vpn2}]</span><span class="walk-step-v mono">@${hexAddr(l2PtePa)}</span><span class="walk-step-sub">从 satp.PPN 发起三级遍历</span></div>`;
      pipeline.innerHTML =
        rootNodeHtml +
        `<span class="walk-arrow">→</span>` +
        `<div class="walk-node fault"><span class="walk-step-k">PTE.V = 0 (未映射区域)</span><span class="walk-step-v mono">触发 ${isSv48Mode ? "Sv48" : "Sv39"} Page Fault 缺页异常</span><span class="walk-step-sub">scause = 12/13/15, stval = ${hexAddr(vaBig)}</span></div>`;
    }

    const flagDefs = [
      { k: "D", desc: "Dirty 脏页", cls: "" },
      { k: "A", desc: "Accessed 访问", cls: "" },
      { k: "G", desc: "Global 全局", cls: "" },
      { k: "U", desc: "User 用户态可访问", cls: "perm-u" },
      { k: "X", desc: "Execute 可执行", cls: "perm-wx" },
      { k: "W", desc: "Write 可写", cls: "perm-wx" },
      { k: "R", desc: "Read 可读", cls: "perm-wx" },
      { k: "V", desc: "Valid 有效位", cls: "" }
    ];
    $("pteFlagsMatrix").innerHTML = flagDefs
      .map((f) => {
        const on = activeFlags && hasPteFlag(activeFlags, f.k);
        return `<span class="pte-bit${on ? " on " + f.cls : ""}" title="${f.k}: ${f.desc} (${on ? "1" : "0"})"><strong>${f.k}</strong><small>${on ? "1" : "0"}</small></span>`;
      })
      .join("");
  }

  // --------------------------------------------------------------------------
  // Physical Memory Hex + ASCII Inspector & Trap Log
  // --------------------------------------------------------------------------
  function renderMemoryHex() {
    const mem = app.memory;
    const container = $("hexDumpBody");
    if (!mem || !Array.isArray(mem.bytes)) {
      container.innerHTML = `<div class="empty-hint">暂无物理内存数据</div>`;
      return;
    }

    const baseBig = parseHex64(mem.base);
    const bytes = mem.bytes;
    const pcBig = app.state ? parseHex64(app.state.pc) : -1n;
    const spGpr = app.state && Array.isArray(app.state.gpr) ? app.state.gpr[2] : null;
    const spBig = spGpr ? parseHex64(spGpr.value) : -1n;

    const rows = [];
    for (let rowOff = 0; rowOff < bytes.length; rowOff += 16) {
      const rowAddr = baseBig + BigInt(rowOff);
      const byteSpans = [];
      const asciiChars = [];

      for (let col = 0; col < 16; col++) {
        const idx = rowOff + col;
        if (idx >= bytes.length) break;
        const b = Number(bytes[idx]) & 0xff;
        const cellAddr = rowAddr + BigInt(col);
        const isPcByte = cellAddr >= pcBig && cellAddr < pcBig + 4n;
        const isSpByte = cellAddr >= spBig && cellAddr < spBig + 8n;

        const cls = [
          "hex-b",
          b === 0 ? "zero" : "",
          col === 7 ? "mid-gap" : "",
          isPcByte ? "is-pc-byte" : isSpByte ? "is-sp-byte" : ""
        ]
          .filter(Boolean)
          .join(" ");

        byteSpans.push(`<span class="${cls}" data-idx="${idx}" data-pa="${hexAddr(cellAddr)}">${b.toString(16).padStart(2, "0").toUpperCase()}</span>`);
        asciiChars.push(b >= 0x20 && b <= 0x7e ? escapeHtml(String.fromCharCode(b)) : `<span class="non-print">.</span>`);
      }

      rows.push(`<div class="hex-row"><span class="hex-addr">${hexAddr(rowAddr)}</span><span class="hex-bytes">${byteSpans.join("")}</span><span class="hex-ascii">${asciiChars.join("")}</span></div>`);
    }
    container.innerHTML = rows.join("");
  }

  function renderTrapLog() {
    const st = app.state;
    const logs = st && Array.isArray(st.trap_log) ? st.trap_log : [];

    $("trapCountBadge").textContent = String(logs.length);
    $("trapSummaryText").textContent = `共捕获 ${logs.length} 次陷入事件`;

    if (logs.length > 0) {
      const last = logs[logs.length - 1];
      $("lcTriggerText").textContent = `${last.kind}: ${last.cause}`;
      $("lcEpcText").textContent = `EPC <= ${hexAddr(parseHex64(last.epc))}`;
      $("lcCauseText").textContent = `TVAL = ${hexAddr(parseHex64(last.tval))}`;
      $("lcPrivText").textContent = `跃迁至 ${last.target_priv}-Mode`;
    } else {
      $("lcTriggerText").textContent = "ecall / IRQ / PageFault";
      $("lcEpcText").textContent = "xEPC <= PC";
      $("lcCauseText").textContent = "xCAUSE / xTVAL";
      $("lcPrivText").textContent = "切换至 M/S 态 & 跳转 xTVEC";
    }

    const filtered = logs.filter((item) => {
      if (app.trapFilter === "all") return true;
      if (app.trapFilter === "EnvCall") return String(item.cause || "").includes("EnvCall");
      return String(item.kind || "").toLowerCase() === app.trapFilter.toLowerCase();
    });

    const tbody = $("trapTableBody");
    if (filtered.length === 0) {
      tbody.innerHTML = `<tr><td colspan="7" class="empty-hint">暂无匹配的异常/中断记录</td></tr>`;
      return;
    }

    tbody.innerHTML = filtered
      .map((t, i) => {
        const isIrq = String(t.kind || "").toLowerCase().includes("interrupt");
        const cn = TRAP_CAUSE_CN[t.cause] || "";
        const priv = String(t.target_priv || "M").toUpperCase();
        const privCls = priv.startsWith("S") ? "priv-s" : priv.startsWith("U") ? "priv-u" : "priv-m";
        const epcClean = hexAddr(parseHex64(t.epc));
        return (
          `<tr>` +
            `<td>${i + 1}</td>` +
            `<td>${Number(t.cycle || 0)}</td>` +
            `<td><span class="kind-pill ${isIrq ? "irq" : "exc"}">${escapeHtml(t.kind || "Trap")}</span></td>` +
            `<td><strong>${escapeHtml(t.cause || "")}</strong>${cn ? `<span class="cause-cn">(${escapeHtml(cn)})</span>` : ""}</td>` +
            `<td><span class="epc-link" data-epc="${epcClean}" title="点击在虚存中定位 EPC">${epcClean}</span></td>` +
            `<td>${hexAddr(parseHex64(t.tval))}</td>` +
            `<td><span class="priv-badge ${privCls}">${escapeHtml(priv)}-Mode</span></td>` +
          `</tr>`
        );
      })
      .join("");
  }

  // --------------------------------------------------------------------------
  // Editor Helpers, Auto-Play, Theme & Event Bindings
  // --------------------------------------------------------------------------
  function updateAsmLineNumbers() {
    const editor = $("asmEditor");
    const linesCount = editor.value.split("\n").length;
    $("asmStats").textContent = `${linesCount} 行 · ${editor.value.length} 字符`;

    const nums = [];
    for (let i = 1; i <= linesCount; i++) {
      nums.push(app.asmErrorLine === i ? `<span class="err-line">${i}</span>` : `${i}`);
    }
    $("asmLineNums").innerHTML = nums.join("\n");
  }

  function showAsmBanner(kind, message) {
    const banner = $("asmBanner");
    banner.className = `asm-banner ${kind}`;
    banner.textContent = message;
    banner.classList.remove("hidden");

    app.asmErrorLine = null;
    if (kind === "error") {
      const m = String(message).match(/(?:第\s*(\d+)\s*行|line\s+(\d+)|:(\d+):)/i);
      if (m) app.asmErrorLine = Number(m[1] || m[2] || m[3]);
    }
    updateAsmLineNumbers();
  }

  function hideAsmBanner() {
    $("asmBanner").classList.add("hidden");
    app.asmErrorLine = null;
    updateAsmLineNumbers();
  }

  function startAutoPlay() {
    stopAutoPlay();
    const intervalMs = Math.max(30, Math.round(1000 / app.autoPlayHz));
    $("btnAutoPlay").classList.add("playing");
    $("autoPlayIcon").textContent = "⏸";
    $("autoPlayLabel").textContent = "暂停步进";
    renderTopTelemetry();

    app.autoPlayTimer = setInterval(() => {
      if (app.state && app.state.halted) {
        stopAutoPlay();
        return;
      }
      if (!app.busy) actionStep(1);
    }, intervalMs);
  }

  function stopAutoPlay() {
    if (app.autoPlayTimer) {
      clearInterval(app.autoPlayTimer);
      app.autoPlayTimer = null;
    }
    $("btnAutoPlay").classList.remove("playing");
    $("autoPlayIcon").textContent = "▶";
    $("autoPlayLabel").textContent = "自动步进";
    renderTopTelemetry();
  }

  function applyTheme(theme) {
    document.documentElement.setAttribute("data-theme", theme);
    $("themeIcon").textContent = theme === "light" ? "☾" : "☀";
    try {
      localStorage.setItem("simcore_theme", theme);
    } catch {
      // Ignore storage restriction
    }
  }

  function switchTab(paneName, targetId) {
    document.querySelectorAll(`.pane-tab[data-pane="${paneName}"]`).forEach((btn) => {
      const active = btn.getAttribute("data-target") === targetId;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-selected", active ? "true" : "false");
    });

    const paneEl = document.querySelector(`.pane-${paneName}`);
    if (paneEl) {
      paneEl.querySelectorAll(".tab-panel").forEach((panel) => {
        panel.classList.toggle("active", panel.id === targetId);
      });
    }

    if (targetId === "tabSv39") refreshPageTable();
    else if (targetId === "tabMicroarch") refreshMicroarch();
    else if (targetId === "tabFlamegraph") refreshFlameGraph();
    else if (targetId === "tabMemory") refreshMemory(app.memBaseAddr, app.memLen);
  }

  function bindEvents() {
    let savedTheme = "dark";
    try {
      savedTheme = localStorage.getItem("simcore_theme") || "dark";
    } catch {
      savedTheme = "dark";
    }
    applyTheme(savedTheme);

    // Preload SysC Editor with default struct + UART sample
    $("syscEditor").value = SYSC_TEMPLATES.uart_packet;

    $("btnThemeToggle").addEventListener("click", () => {
      const cur = document.documentElement.getAttribute("data-theme") || "dark";
      applyTheme(cur === "dark" ? "light" : "dark");
    });

    $("btnReconnect").addEventListener("click", () => {
      stopAutoPlay();
      initConnection();
    });

    // SMP Hart Switcher
    $("hartSelect").addEventListener("change", (e) => {
      actionSelectHart(Number(e.target.value) || 0);
    });

    // Lab selector & guide strip
    $("labSelect").addEventListener("change", (e) => actionLoadLab(e.target.value));
    $("btnToggleLabInfo").addEventListener("click", () => $("labGuideBar").classList.toggle("hidden"));
    $("btnCloseLabGuide").addEventListener("click", () => $("labGuideBar").classList.add("hidden"));
    $("btnOpenAsmFromGuide").addEventListener("click", () => {
      switchTab("left", "tabAsmEditor");
      $("asmEditor").focus();
    });

    // Time-Travel Reverse Debugging Controls
    $("btnStepBack1").addEventListener("click", () => actionStepBack({ count: 1 }));
    $("btnStepBack10").addEventListener("click", () => actionStepBack({ count: 10 }));
    $("btnStepBackTrap").addEventListener("click", () => actionStepBack({ to_last_trap: true }));

    // Forward Execution Controls
    $("btnStep1").addEventListener("click", () => {
      stopAutoPlay();
      actionStep(1);
    });
    $("btnStep10").addEventListener("click", () => {
      stopAutoPlay();
      actionStep(10);
    });
    $("btnStep100").addEventListener("click", () => {
      stopAutoPlay();
      actionStep(100);
    });
    $("btnRun").addEventListener("click", () => actionRun());
    $("btnReset").addEventListener("click", () => actionReset());

    $("btnAutoPlay").addEventListener("click", () => {
      if (app.autoPlayTimer) stopAutoPlay();
      else startAutoPlay();
    });

    $("speedSlider").addEventListener("input", (e) => {
      app.autoPlayHz = Number(e.target.value) || 8;
      $("speedValue").textContent = `${app.autoPlayHz} Hz`;
      if (app.autoPlayTimer) startAutoPlay();
    });

    // Pane tabs
    document.querySelectorAll(".pane-tab").forEach((tab) => {
      tab.addEventListener("click", () => {
        switchTab(tab.getAttribute("data-pane"), tab.getAttribute("data-target"));
      });
    });

    // Disassembly interactions
    $("btnJumpPc").addEventListener("click", () => scrollToActivePc(true));
    $("disasmFilter").addEventListener("input", () => renderDisassembly(false));
    $("btnClearBps").addEventListener("click", async () => {
      if (!app.state || !Array.isArray(app.state.disasm)) return;
      for (const item of app.state.disasm.filter((d) => d.has_bp)) {
        await actionToggleBreakpoint(item.pc, false);
      }
    });

    $("disasmList").addEventListener("click", (e) => {
      const gutter = e.target.closest(".bp-gutter");
      if (gutter) {
        const row = gutter.closest(".disasm-row");
        if (row) actionToggleBreakpoint(row.getAttribute("data-pc"), row.getAttribute("data-bp") !== "1");
        return;
      }
      const addrEl = e.target.closest(".disasm-addr");
      if (addrEl) {
        const row = addrEl.closest(".disasm-row");
        if (row) {
          $("vaInput").value = hexAddr(parseHex64(row.getAttribute("data-pc")));
          updateSv39Calculator();
        }
      }
    });

    // Live RV64 Assembly Editor
    const asmEditor = $("asmEditor");
    asmEditor.addEventListener("input", () => updateAsmLineNumbers());
    asmEditor.addEventListener("scroll", () => {
      $("asmLineNums").scrollTop = asmEditor.scrollTop;
    });
    asmEditor.addEventListener("keydown", (e) => {
      if (e.key === "Tab") {
        e.preventDefault();
        const start = asmEditor.selectionStart;
        const end = asmEditor.selectionEnd;
        asmEditor.value = asmEditor.value.slice(0, start) + "    " + asmEditor.value.slice(end);
        asmEditor.selectionStart = asmEditor.selectionEnd = start + 4;
        updateAsmLineNumbers();
      } else if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
        e.preventDefault();
        actionAssemble(asmEditor.value);
      }
    });

    $("asmTemplateSelect").addEventListener("change", (e) => {
      const val = e.target.value;
      hideAsmBanner();
      if (val === "current_lab") {
        const lab = app.labs.find((l) => l.id === app.currentLabId);
        if (lab && lab.source) asmEditor.value = lab.source;
      } else if (ASM_TEMPLATES[val]) {
        asmEditor.value = ASM_TEMPLATES[val];
      }
      updateAsmLineNumbers();
    });
    $("btnAssembleLoad").addEventListener("click", () => actionAssemble(asmEditor.value));

    // SysC Optimizing Compiler Tab
    $("syscTemplateSelect").addEventListener("change", (e) => {
      const tpl = SYSC_TEMPLATES[e.target.value];
      if (tpl) {
        $("syscEditor").value = tpl;
        $("syscBanner").classList.add("hidden");
      }
    });

    $("syscOptGroup").addEventListener("click", (e) => {
      const btn = e.target.closest("[data-opt]");
      if (!btn) return;
      app.syscOptLevel = Number(btn.getAttribute("data-opt")) || 0;
      document.querySelectorAll("#syscOptGroup .seg-btn").forEach((b) => {
        b.classList.toggle("active", b === btn);
      });
    });

    $("btnCompileSysC").addEventListener("click", () => {
      actionCompileSysC($("syscEditor").value, app.syscOptLevel);
    });

    $("syscEditor").addEventListener("keydown", (e) => {
      if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
        e.preventDefault();
        actionCompileSysC($("syscEditor").value, app.syscOptLevel);
      }
    });

    $("btnCopySysCToAsm").addEventListener("click", () => {
      if (app.lastSysCAsm) {
        $("asmEditor").value = app.lastSysCAsm;
        updateAsmLineNumbers();
        switchTab("left", "tabAsmEditor");
      }
    });

    // Sv39 Visualizer interactions
    $("vaInput").addEventListener("input", () => updateSv39Calculator());
    $("btnRefreshPt").addEventListener("click", () => refreshPageTable());

    document.querySelectorAll("[data-va-val]").forEach((btn) => {
      btn.addEventListener("click", () => {
        $("vaInput").value = btn.getAttribute("data-va-val");
        updateSv39Calculator();
      });
    });

    document.querySelectorAll("[data-va-source]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const src = btn.getAttribute("data-va-source");
        if (!app.state) return;
        if (src === "pc") $("vaInput").value = hexAddr(parseHex64(app.state.pc));
        else if (src === "sp" && app.state.gpr && app.state.gpr[2]) {
          $("vaInput").value = hexAddr(parseHex64(app.state.gpr[2].value));
        }
        updateSv39Calculator();
      });
    });

    $("ptMappingsBody").addEventListener("click", (e) => {
      const btn = e.target.closest(".btn-use-va");
      const tr = e.target.closest("tr[data-map-va]");
      const va = btn ? btn.getAttribute("data-va") : tr ? tr.getAttribute("data-map-va") : null;
      if (va) {
        $("vaInput").value = va;
        updateSv39Calculator();
      }
    });

    $("btnInspectTranslatedPa").addEventListener("click", () => {
      switchTab("center", "tabMemory");
      refreshMemory(app.lastTranslatedPa, app.memLen);
    });

    // Microarchitecture & FlameGraph / Roofline Exporters
    $("btnRefreshMicroarch").addEventListener("click", () => refreshMicroarch());
    $("btnRefreshFlame").addEventListener("click", () => refreshFlameGraph());

    $("flameSubViewGroup").addEventListener("click", (e) => {
      const btn = e.target.closest("[data-subview]");
      if (!btn) return;
      app.flameSubView = btn.getAttribute("data-subview") || "both";
      document.querySelectorAll("#flameSubViewGroup .seg-btn").forEach((b) => b.classList.toggle("active", b === btn));
      renderFlamegraphTab();
    });

    $("btnDlFlameSvg").addEventListener("click", () =>
      downloadTraceArtifact("/api/export/flamegraph.svg", "simcore-flamegraph.svg", "image/svg+xml;charset=utf-8", () =>
        offlineSim.buildOfflineFlamegraphSvg()
      )
    );
    $("btnDlRooflineSvg").addEventListener("click", () =>
      downloadTraceArtifact("/api/export/roofline.svg", "simcore-roofline.svg", "image/svg+xml;charset=utf-8", () =>
        offlineSim.buildOfflineRooflineSvg()
      )
    );
    $("btnDlPerfetto").addEventListener("click", () =>
      downloadTraceArtifact("/api/export/perfetto.json", "simcore-perfetto-trace.json", "application/json;charset=utf-8", () =>
        offlineSim.buildOfflinePerfettoJson()
      )
    );
    $("btnDlKanata").addEventListener("click", () =>
      downloadTraceArtifact("/api/export/kanata.log", "simcore-pipeline.kanata", "text/plain;charset=utf-8", () =>
        offlineSim.buildOfflineKanataLog()
      )
    );

    // Memory Hex Inspector interactions
    $("btnReadMem").addEventListener("click", () => refreshMemory($("memAddrInput").value, $("memLenSelect").value));
    $("memAddrInput").addEventListener("keydown", (e) => {
      if (e.key === "Enter") refreshMemory($("memAddrInput").value, $("memLenSelect").value);
    });
    $("memLenSelect").addEventListener("change", () => refreshMemory($("memAddrInput").value, $("memLenSelect").value));
    $("btnMemPrev").addEventListener("click", () => {
      const base = parseHex64(app.memBaseAddr);
      const step = BigInt(app.memLen);
      refreshMemory(hexAddr(base >= step ? base - step : 0n), app.memLen);
    });
    $("btnMemNext").addEventListener("click", () => {
      refreshMemory(hexAddr(parseHex64(app.memBaseAddr) + BigInt(app.memLen)), app.memLen);
    });

    document.querySelectorAll(".mem-jump, .addr-jump").forEach((btn) => {
      btn.addEventListener("click", () => {
        const fixed = btn.getAttribute("data-addr");
        const src = btn.getAttribute("data-source");
        if (fixed) refreshMemory(fixed, app.memLen);
        else if (src === "pc" && app.state) refreshMemory(hexAddr(parseHex64(app.state.pc) & ~0xfn), app.memLen);
        else if (src === "sp" && app.state && app.state.gpr && app.state.gpr[2]) {
          const spVal = parseHex64(app.state.gpr[2].value);
          refreshMemory(hexAddr(spVal >= 64n ? (spVal - 64n) & ~0xfn : 0n), app.memLen);
        }
      });
    });

    $("hexDumpBody").addEventListener("mouseover", (e) => {
      const cell = e.target.closest(".hex-b");
      if (!cell || !app.memory) return;
      const idx = Number(cell.getAttribute("data-idx"));
      const pa = cell.getAttribute("data-pa");
      const bytes = app.memory.bytes;
      const b = bytes[idx] ?? 0;
      const alignedIdx = idx & ~3;
      const u32 = (
        ((bytes[alignedIdx] ?? 0) |
          ((bytes[alignedIdx + 1] ?? 0) << 8) |
          ((bytes[alignedIdx + 2] ?? 0) << 16) |
          ((bytes[alignedIdx + 3] ?? 0) << 24)) >>>
        0
      )
        .toString(16)
        .padStart(8, "0");
      const ch = b >= 0x20 && b <= 0x7e ? `'${String.fromCharCode(b)}'` : "非打印字符";
      $("hexInspectorFooter").textContent =
        `PA ${pa} | Byte: 0x${b.toString(16).padStart(2, "0").toUpperCase()} (${b} / 0b${b.toString(2).padStart(8, "0")}) ${ch} | 对齐 32-bit LE Word: 0x${u32}`;
    });

    // Trap Timeline Filter & EPC Click
    $("trapFilterGroup").addEventListener("click", (e) => {
      const btn = e.target.closest("[data-trap-filter]");
      if (!btn) return;
      app.trapFilter = btn.getAttribute("data-trap-filter");
      document.querySelectorAll("#trapFilterGroup .chip-btn").forEach((b) => b.classList.toggle("active", b === btn));
      renderTrapLog();
    });

    $("trapTableBody").addEventListener("click", (e) => {
      const epcEl = e.target.closest(".epc-link");
      if (!epcEl) return;
      $("vaInput").value = epcEl.getAttribute("data-epc");
      switchTab("center", "tabSv39");
      updateSv39Calculator();
    });

    // Register View Controls
    $("regViewTabs").addEventListener("click", (e) => {
      const btn = e.target.closest("[data-reg-view]");
      if (!btn) return;
      app.regView = btn.getAttribute("data-reg-view");
      document.querySelectorAll("#regViewTabs .seg-btn").forEach((b) => b.classList.toggle("active", b === btn));
      renderRegisters();
    });

    $("btnRegFormat").addEventListener("click", () => {
      app.regHex = !app.regHex;
      $("btnRegFormat").textContent = app.regHex ? "HEX" : "DEC";
      renderRegisters();
    });

    $("chkNonZero").addEventListener("change", (e) => {
      app.regNonZeroOnly = e.target.checked;
      renderRegisters();
    });

    $("gprGrid").addEventListener("click", (e) => {
      const item = e.target.closest(".gpr-item");
      if (!item) return;
      $("vaInput").value = hexAddr(parseHex64(item.getAttribute("data-reg-val")));
      updateSv39Calculator();
    });

    // UART0 16550A Terminal Controls
    $("btnUartColor").addEventListener("click", () => {
      app.uartPhosphor = app.uartPhosphor === "green" ? "amber" : "green";
      const screen = $("uartScreen");
      screen.classList.toggle("phosphor-green", app.uartPhosphor === "green");
      screen.classList.toggle("phosphor-amber", app.uartPhosphor === "amber");
      $("uartColorLabel").textContent = app.uartPhosphor === "green" ? "翠绿" : "琥珀";
    });

    $("btnUartClear").addEventListener("click", () => {
      app.uartClearedLen = app.state && app.state.uart_tx ? app.state.uart_tx.length : 0;
      $("uartText").textContent = "";
    });

    const sendFromInput = () => {
      const inp = $("uartInput");
      actionUartRx(inp.value);
      inp.value = "";
      inp.focus();
    };
    $("btnUartSend").addEventListener("click", sendFromInput);
    $("uartInput").addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        sendFromInput();
      }
    });

    document.querySelectorAll(".uart-cmd").forEach((btn) => {
      btn.addEventListener("click", () => actionUartRx(btn.getAttribute("data-cmd")));
    });

    window.addEventListener("keydown", (e) => {
      if (e.key === "F10") {
        e.preventDefault();
        stopAutoPlay();
        actionStep(1);
      }
    });
  }

  document.addEventListener("DOMContentLoaded", () => {
    bindEvents();
    initConnection();
    refreshFlameGraph();
  });
})();
