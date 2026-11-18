/* ============================================================================
 * SimCore Studio — Frontend Workbench & Offline Fallback Simulator
 * University: 复旦大学 | Team: SimCore
 * 100% Offline Self-Contained ES2022 Script (Zero External Dependencies)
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
    ["mhartid", 0xf14], ["misa", 0x301], ["time", 0xc01], ["cycle", 0xc00]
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
# 物理内存入口: 0x80000000 | UART0 THR: 0x10000000
.text
_start:
    lui     t0, 0x10000          # t0 = 0x10000000 (UART0 MMIO 基址)
    addi    a1, zero, 0          # 计数器清零
    la      a0, msg              # 加载字符串首地址
print_loop:
    lbu     t1, 0(a0)            # 读取一字节字符
    beq     t1, zero, done       # 遇到 '\\0' 结束循环
    sb      t1, 0(t0)            # 写入 UART0 发送保持寄存器 (THR)
    addi    a0, a0, 1            # 指针递增
    addi    a1, a1, 1            # 已发送字符计数 +1
    j       print_loop
done:
    ebreak                       # 触发调试停机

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
    addi    t0, t0, 1            # i += 1
    j       sum_loop
finish:
    mv      a0, a1               # 返回值 a0 = 55 (0x37)
    ebreak
`,
    csr_trap: `# SimCore 在线汇编示例 3：特权 CSR 配置与 ecall 异常自陷流水线
.text
_start:
    la      t0, trap_vector      # 加载异常入口地址
    csrrw   zero, mtvec, t0      # 写入 mtvec (0x305)
    addi    a7, zero, 64         # 系统调用号 SYS_write = 64
    addi    a0, zero, 1          # fd = stdout
    ecall                        # 触发同步异常 -> 跳转 trap_vector
    addi    s1, zero, 0x42       # 从 mret 返回后继续执行该指令!
    ebreak

trap_vector:
    csrrs   t1, mcause, zero     # 读取异常原因 mcause
    csrrs   t2, mepc, zero       # 读取触发地址 mepc
    addi    t2, t2, 4            # mepc + 4 跳过 ecall 指令
    csrrw   zero, mepc, t2       # 更新返回地址
    lui     t3, 0x10000
    addi    t4, zero, 84         # 'T' (Trap Handled!)
    sb      t4, 0(t3)
    addi    t4, zero, 10         # '\\n'
    sb      t4, 0(t3)
    mret                         # 从 M 态异常返回
`
  };

  // --------------------------------------------------------------------------
  // Built-in Five Progressive OS Labs (Offline Fallback Catalog)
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
    .asciz "[Lab1] Hello from Fudan SimCore Bare-Metal UART0!\\n"
`
    },
    {
      id: "lab2_timer_trap",
      title: "Lab 2: M/S 特权级切换与 CLINT 时钟中断",
      category: "特权级与中断",
      description: "配置 medeleg/mideleg 中断委托与 mstatus.MPP，通过 mret 从 M 态降权进入 S 态内核，并处理 CLINT 时钟中断与环境调用异常。",
      source: `# Lab 2: M/S 特权级跃迁与异常委托验证
.text
_start:
    lui     sp, 0x80010
    la      t0, m_trap_entry
    csrrw   zero, mtvec, t0      # 设置 M 态异常向量表
    li      t1, 0x0800           # mstatus.MPP = 01 (Supervisor)
    csrrs   zero, mstatus, t1
    la      t2, supervisor_main
    csrrw   zero, mepc, t2       # 设置降权目标地址
    mret                         # 跃迁至 S-Mode!

supervisor_main:
    addi    a7, zero, 1          # SBI console putchar 调用
    addi    a0, zero, 83         # 'S'
    ecall                        # EnvCallFromS -> M 态捕获处理
    ebreak

m_trap_entry:
    lui     t3, 0x10000
    sb      a0, 0(t3)            # 代行输出字符 'S'
    addi    t4, zero, 10
    sb      t4, 0(t3)
    csrrs   t5, mepc, zero
    addi    t5, t5, 4
    csrrw   zero, mepc, t5
    mret
`
    },
    {
      id: "lab3_sv39_mmu",
      title: "Lab 3: Sv39 三级页表与虚拟内存管理",
      category: "虚拟内存",
      description: "在物理内存 0x80002000 构建 RISC-V Sv39 三级页表，建立内核恒等映射、高半核 2MiB 大页映射与 UART 外设映射，写入 satp 并执行 sfence.vma 开启分页。",
      source: `# Lab 3: Sv39 三级页表构建与 satp 激活
.text
_start:
    lui     sp, 0x80010
    lui     t0, 0x80002          # 根页表物理页基址 0x80002000 (PPN=0x80002)
    li      t1, 0x200000cf       # PPN=0x80000, Flags=DAG-XWRV (恒等映射大页)
    sd      t1, 16(t0)           # 写入 VPN[2]=2 页表项
    li      t2, 0x8000000000080002 # MODE=8 (Sv39), PPN=0x80002
    csrrw   zero, satp, t2       # 激活 Sv39 硬件地址转换!
    sfence.vma                   # 刷新快表 TLB
    lui     t3, 0x10000
    addi    a0, zero, 86         # 'V' (Virtual Memory Enabled)
    sb      a0, 0(t3)
    addi    a0, zero, 77         # 'M'
    sb      a0, 0(t3)
    addi    a0, zero, 10
    sb      a0, 0(t3)
    ebreak
`
    },
    {
      id: "lab4_multitask_simos",
      title: "Lab 4: 多任务上下文切换与系统调用 (SimOS)",
      category: "进程与系统调用",
      description: "运行教学微内核 SimOS，支持 U 态进程通过 ecall 发起 SYS_write / SYS_yield 系统调用、S 态 Trap 栈帧保护与时间片轮转调度，支持串口交互命令。",
      source: `# Lab 4: SimOS 微内核系统调用与协程/进程轮转
.text
_start:
    lui     sp, 0x80010          # 内核栈顶 0x80010000
    la      t0, s_trap_vec
    csrrw   zero, mtvec, t0      # 注册系统调用分发入口
    addi    s0, zero, 0          # 调度轮次计数 ticks = 0
task_loop:
    addi    a7, zero, 64         # SYS_write
    addi    a0, s0, 48           # 输出当前任务轮次 ASCII '0' + s0
    ecall                        # 触发系统调用陷入内核
    addi    s0, s0, 1
    addi    t1, zero, 3
    blt     s0, t1, task_loop    # 轮转 3 个时间片
    ebreak

s_trap_vec:
    lui     t2, 0x10000          # UART0 THR
    addi    t3, zero, 91         # '['
    sb      t3, 0(t2)
    sb      a0, 0(t2)            # 打印任务槽编号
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
      description: "探测 0x10001000 处的 VirtIO-MMIO 块设备魔数 0x74726976 ('virt')，配置 Virtqueue 描述符环并发起扇区 DMA 读写与 PLIC 中断确认。",
      source: `# Lab 5: VirtIO-MMIO 设备探测与块设备队列初始化
.text
_start:
    lui     sp, 0x80010
    li      s0, 0x10001000       # VirtIO0 MMIO 基址
    lw      a0, 0(s0)            # 读取 MagicValue 偏移 0x00 (期望 0x74726976 'virt')
    lw      a1, 4(s0)            # 读取 Version 偏移 0x04 (期望 2)
    lw      a2, 8(s0)            # 读取 DeviceID 偏移 0x08 (2 = Block Device)
    lui     t0, 0x10000          # UART0 输出探测成功标志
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
    .asciz "[VirtIO-Blk] Probed magic=0x74726976 dev=2 sector0 ready.\\n"
`
    },
    {
      id: "lab6_pipeline_hazard",
      title: "Lab 6: 五级流水线数据冒险与分支预测剖析",
      category: "体系结构",
      description: "通过密集 Load-Use 数据依赖与嵌套条件分支负载，对比数据前递 (Forwarding) 与 GShare/Tournament 分支预测器对 IPC 的影响。",
      source: `# Lab 6: 流水线 Load-Use 冒险与循环分支密集基准
.text
_start:
    lui     sp, 0x80010
    addi    t0, sp, -16
    addi    t1, zero, 7
    sd      t1, 0(t0)
    ld      t2, 0(t0)            # Load-Use 紧邻依赖 (触发 1 周期气泡分析)
    add     a0, t2, t1
    addi    t3, zero, 6          # 循环 6 次训练分支历史表 BHT/GShare
branch_bench:
    addi    a0, a0, 3
    addi    t3, t3, -1
    bnez    t3, branch_bench
    lui     t4, 0x10000
    addi    t5, zero, 80         # 'P' (Pipeline Bench Done)
    sb      t5, 0(t4)
    addi    t5, zero, 10
    sb      t5, 0(t4)
    ebreak
`
    },
    {
      id: "lab7_smp_mesi",
      title: "Lab 7: 多核 SMP 自旋锁与 MESI 缓存一致性",
      category: "多核并发",
      description: "模拟多 Hart 共享缓存行读写与乒乓效应 (False Sharing)，剖析 MESI 监听协议下 BusRd / BusRdX / Invalidation 状态跃迁。",
      source: `# Lab 7: SMP 共享内存临界区与缓存行对齐访问实验
.text
_start:
    lui     sp, 0x80010
    csrr    a1, mhartid          # 读取当前硬件线程号 Hart ID
    addi    s0, sp, -64          # 64B 对齐共享缓存行首地址
    addi    t0, zero, 1
    sd      t0, 0(s0)            # 写入锁变量 (触发 MESI Modified 独占跃迁)
    ld      a0, 0(s0)            # 本地命中读取临界区计数
    addi    a0, a0, 41
    sd      zero, 0(s0)          # 释放自旋锁
    lui     t1, 0x10000
    addi    t2, zero, 77         # 'M' (MESI Coherency Verified)
    sb      t2, 0(t1)
    addi    t2, zero, 10
    sb      t2, 0(t1)
    ebreak
`
    },
    {
      id: "lab8_sysc_kernel",
      title: "Lab 8: SysC 编译器生成内核例程与时光倒流调试",
      category: "编译与追踪",
      description: "运行由 SysC 编译子系统经 TAC IR 常量折叠与窥孔优化生成的 RV64 栈帧调用代码，结合检查点追踪定位寄存器与内存状态变迁。",
      source: `# Lab 8: SysC 编译器生成的 RV64 标准栈帧函数调用代码
.text
_start:
    lui     sp, 0x80010
    addi    a0, zero, 12
    addi    a1, zero, 30
    jal     ra, sysc_compute     # 调用编译生成的内核计算函数
    lui     t0, 0x10000
    sb      a0, 0(t0)            # 输出计算结果字符 '*' (42)
    addi    t1, zero, 10
    sb      t1, 0(t0)
    ebreak

sysc_compute:
    addi    sp, sp, -16          # 建立标准 ABI 栈帧
    sd      s0, 8(sp)
    add     a0, a0, a1           # 12 + 30 = 42 ('*')
    ld      s0, 8(sp)
    addi    sp, sp, 16
    ret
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
      if (s.startsWith("0x") || s.startsWith("0X")) {
        return BigInt(s) & MASK64;
      }
      if (s.startsWith("-")) {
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
  // Client-Side Offline Demo Simulator & Two-Pass Mini RV64 Assembler
  // (Used ONLY when backend is unreachable / opened via file://)
  // --------------------------------------------------------------------------
  class OfflineSimEngine {
    constructor() {
      this.dramBase = 0x80000000n;
      this.dramSize = 128 * 1024; // 128 KiB sparse/typed buffer for demo
      this.dram = new Uint8Array(this.dramSize);
      this.breakpoints = new Set();
      this.currentLabId = "lab4_multitask_simos";
      this.sourceText = OFFLINE_LABS[3].source;
      this.bootPreset("lab4_multitask_simos", true);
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
        ["mip",     0n]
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
    }

    bootPreset(labId, populateRichTrace = false) {
      const lab = OFFLINE_LABS.find((l) => l.id === labId) || OFFLINE_LABS[0];
      this.currentLabId = lab.id;
      this.sourceText = lab.source;
      this.dram.fill(0);
      this.resetAllRegs();

      // Configure default page table state depending on lab
      if (lab.id === "lab1_hello_uart" || lab.id === "lab2_timer_trap") {
        this.csrs.set("satp", 0n);
      } else {
        this.csrs.set("satp", 0x8000000000080002n);
      }

      const res = this.assembleAndLoad(lab.source, true);
      if (res.error) {
        this.uartTx = `[Offline Init Error] ${res.error}\n`;
      }

      // Populate rich architectural trace on initial offline boot so every tab shines immediately
      if (populateRichTrace) {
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
          "OpenSBI / SimCore Firmware v1.0 (RV64IMAC · Sv39)\n" +
          "Booting Fudan SimOS Microkernel at 0x80000000...\n" +
          "[MMU] Sv39 Root Page Table @ PA 0x80002000 enabled.\n" +
          "[Sched] Init tasks: pid=1 (shell), pid=2 (worker)\n" +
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
      }
    }

    readByte(addr) {
      const a = BigInt(addr) & MASK64;
      if (a >= this.dramBase && a < this.dramBase + BigInt(this.dramSize)) {
        return this.dram[Number(a - this.dramBase)];
      }
      // UART0 LSR (0x10000005): Transmitter empty bit 5 & 6 ready
      if (a === 0x10000005n) return 0x60;
      // VirtIO0 Magic "virt" (0x74726976 LE) at 0x10001000, Version=2 at +4, DeviceID=2 at +8
      if (a >= 0x10001000n && a < 0x10001010n) {
        const virtHdr = [0x76, 0x69, 0x72, 0x74, 2, 0, 0, 0, 2, 0, 0, 0, 0x55, 0x4d, 0x45, 0x51];
        return virtHdr[Number(a - 0x10001000n)] || 0;
      }
      // CLINT mtime low bytes at 0x0200bff8
      if (a >= 0x0200bff8n && a < 0x0200c000n) {
        const shift = Number(a - 0x0200bff8n) * 8;
        return Number((BigInt(this.cycles * 10) >> BigInt(shift)) & 0xffn);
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
        // Pass 1: Tokenize, expand pseudos, collect symbol addresses
        for (let idx = 0; idx < lines.length; idx++) {
          const lineNo = idx + 1;
          let rawLine = lines[idx];
          // Strip comments (# or //) outside quotes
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

          // Extract one or more labels on the line
          while (/^[A-Za-z_.$][A-Za-z0-9_.$]*\s*:/.test(line)) {
            const colon = line.indexOf(":");
            const lbl = line.slice(0, colon).trim();
            labels.set(lbl, pcCursor);
            line = line.slice(colon + 1).trim();
          }
          if (!line) continue;

          // Directives
          if (line.startsWith(".")) {
            const mDir = line.match(/^(\.[A-Za-z0-9_]+)\s*(.*)$/);
            if (!mDir) throw new Error(`第 ${lineNo} 行语法错误: 无法识别伪操作 '${line}'`);
            const dir = mDir[1].toLowerCase();
            const rest = mDir[2].trim();
            if (dir === ".text" || dir === ".data" || dir === ".rodata" || dir === ".bss" || dir === ".globl" || dir === ".global" || dir === ".section") {
              if (dir === ".data") {
                pcCursor = ((pcCursor + 3) & ~3) >>> 0;
              }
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
                pcCursor += 4;
              }
              continue;
            }
            throw new Error(`第 ${lineNo} 行语法错误: 不支持的汇编伪指令 '${dir}'`);
          }

          // Instruction mnemonic + operands
          const spIdx = line.search(/\s/);
          const mnem = (spIdx === -1 ? line : line.slice(0, spIdx)).toLowerCase();
          const opsRaw = spIdx === -1 ? "" : line.slice(spIdx + 1).trim();
          const ops = opsRaw ? opsRaw.split(",").map((s) => s.trim()) : [];

          const emit = (m, o, textOverride) => {
            items.push({ kind: "inst", addr: pcCursor, mnem: m, ops: o, lineNo, text: textOverride || `${m} ${o.join(", ")}`.trim() });
            pcCursor += 4;
          };

          // Expand common pseudoinstructions
          if (mnem === "nop") {
            emit("addi", ["zero", "zero", "0"], "nop");
          } else if (mnem === "mv") {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: mv 需要 2 个操作数`);
            emit("addi", [ops[0], ops[1], "0"], `mv ${ops[0]}, ${ops[1]}`);
          } else if (mnem === "not") {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: not 需要 2 个操作数`);
            emit("xori", [ops[0], ops[1], "-1"], `not ${ops[0]}, ${ops[1]}`);
          } else if (mnem === "neg") {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: neg 需要 2 个操作数`);
            emit("sub", [ops[0], "zero", ops[1]], `neg ${ops[0]}, ${ops[1]}`);
          } else if (mnem === "j") {
            if (ops.length !== 1) throw new Error(`第 ${lineNo} 行: j 需要 1 个目标标签`);
            emit("jal", ["zero", ops[0]], `j ${ops[0]}`);
          } else if (mnem === "jal" && ops.length === 1) {
            emit("jal", ["ra", ops[0]], `jal ra, ${ops[0]}`);
          } else if (mnem === "jr") {
            emit("jalr", ["zero", `0(${ops[0]})`], `jr ${ops[0]}`);
          } else if (mnem === "ret") {
            emit("jalr", ["zero", "0(ra)"], "ret");
          } else if (mnem === "beqz") {
            emit("beq", [ops[0], "zero", ops[1]], `beqz ${ops[0]}, ${ops[1]}`);
          } else if (mnem === "bnez") {
            emit("bne", [ops[0], "zero", ops[1]], `bnez ${ops[0]}, ${ops[1]}`);
          } else if (mnem === "bgt") {
            emit("blt", [ops[1], ops[0], ops[2]], `bgt ${ops[0]}, ${ops[1]}, ${ops[2]}`);
          } else if (mnem === "ble") {
            emit("bge", [ops[1], ops[0], ops[2]], `ble ${ops[0]}, ${ops[1]}, ${ops[2]}`);
          } else if (mnem === "la") {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: la 需要 2 个操作数`);
            items.push({ kind: "la_hi", addr: pcCursor, rd: ops[0], sym: ops[1], lineNo });
            pcCursor += 4;
            items.push({ kind: "la_lo", addr: pcCursor, rd: ops[0], sym: ops[1], basePc: pcCursor - 4, lineNo });
            pcCursor += 4;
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
              if (lo !== 0) {
                emit("addi", [ops[0], ops[0], String(lo)], `addi ${ops[0]}, ${ops[0]}, ${lo}`);
              }
            } else {
              // 64-bit constant macro instruction stored cleanly for offline execution
              items.push({ kind: "li64", addr: pcCursor, rd: ops[0], imm64: valBig, lineNo, text: `li ${ops[0]}, ${ops[1]}` });
              pcCursor += 4;
            }
          } else if (mnem === "csrr") {
            emit("csrrs", [ops[0], ops[1], "zero"], `csrr ${ops[0]}, ${ops[1]}`);
          } else if (mnem === "csrw") {
            emit("csrrw", ["zero", ops[0], ops[1]], `csrw ${ops[0]}, ${ops[1]}`);
          } else if (mnem === "csrs") {
            emit("csrrs", ["zero", ops[0], ops[1]], `csrs ${ops[0]}, ${ops[1]}`);
          } else {
            emit(mnem, ops, `${mnem}${ops.length ? " " + ops.join(", ") : ""}`);
          }
        }

        if (items.length === 0) {
          throw new Error("第 1 行语法错误: 汇编源码为空，未包含任何有效指令");
        }

        // Pass 2: Encode 32-bit machine words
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
          const offset = m[1] ? parseImm(m[1], lineNo) : 0;
          const rs1 = parseReg(m[2], lineNo);
          return { offset, rs1 };
        };

        const resolveTarget = (tok, curPc, lineNo) => {
          if (labels.has(tok)) return labels.get(tok) - curPc;
          return parseImm(tok, lineNo);
        };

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
          rem:  [0x01, 6, 0x33], addw: [0x00, 0, 0x3b], subw: [0x20, 0, 0x3b]
        };
        const I_ALU = {
          addi: 0, slti: 2, sltiu: 3, xori: 4, ori: 6, andi: 7
        };
        const LOADS = {
          lb: 0, lh: 1, lw: 2, ld: 3, lbu: 4, lhu: 5, lwu: 6
        };
        const STORES = {
          sb: 0, sh: 1, sw: 2, sd: 3
        };
        const BRANCHES = {
          beq: 0, bne: 1, blt: 4, bge: 5, bltu: 6, bgeu: 7
        };
        const CSR_OPS = {
          csrrw: 1, csrrs: 2, csrrc: 3
        };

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
            const rd = parseReg(ops[0], lineNo);
            const imm = parseImm(ops[1], lineNo);
            word = encodeU(imm, rd, mnem === "lui" ? 0x37 : 0x17);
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
            const imm = mnem === "srai" ? (0x400 | shamt) : shamt;
            word = encodeI(imm, parseReg(ops[1], lineNo), mnem === "slli" ? 1 : 5, parseReg(ops[0], lineNo), 0x13);
          } else if (mnem in LOADS) {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: ${mnem} 格式应为 rd, offset(rs1)`);
            const rd = parseReg(ops[0], lineNo);
            const { offset, rs1 } = parseMemOp(ops[1], lineNo);
            word = encodeI(offset, rs1, LOADS[mnem], rd, 0x03);
          } else if (mnem in STORES) {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: ${mnem} 格式应为 rs2, offset(rs1)`);
            const rs2 = parseReg(ops[0], lineNo);
            const { offset, rs1 } = parseMemOp(ops[1], lineNo);
            word = encodeS(offset, rs2, rs1, STORES[mnem], 0x23);
          } else if (mnem in BRANCHES) {
            if (ops.length !== 3) throw new Error(`第 ${lineNo} 行: ${mnem} 需要 rs1, rs2, label`);
            const rs1 = parseReg(ops[0], lineNo);
            const rs2 = parseReg(ops[1], lineNo);
            const rel = resolveTarget(ops[2], addr, lineNo);
            word = encodeB(rel, rs2, rs1, BRANCHES[mnem], 0x63);
          } else if (mnem === "jal") {
            if (ops.length !== 2) throw new Error(`第 ${lineNo} 行: jal 需要 rd, label`);
            const rd = parseReg(ops[0], lineNo);
            const rel = resolveTarget(ops[1], addr, lineNo);
            word = encodeJ(rel, rd, 0x6f);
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
          } else if (mnem === "ecall") {
            word = 0x00000073;
          } else if (mnem === "ebreak") {
            word = 0x00100073;
          } else if (mnem === "mret") {
            word = 0x30200073;
          } else if (mnem === "sret") {
            word = 0x10200073;
          } else if (mnem === "wfi") {
            word = 0x10500073;
          } else if (mnem === "sfence.vma" || mnem === "fence") {
            word = mnem === "fence" ? 0x0ff0000f : 0x12000073;
          } else {
            throw new Error(`第 ${lineNo} 行语法错误: 未知或不支持的 RISC-V 指令助记符 '${mnem}'`);
          }

          for (let i = 0; i < 4; i++) encodedBytes.set(addr + i, (word >>> (i * 8)) & 0xff);
          meta.set(addr, { word, text: it.text });
        }

        // Commit into offline DRAM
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

    stepOne() {
      if (this.halted) return false;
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
        // LUI
        setRd(signExtend(BigInt(inst & 0xfffff000), 32));
      } else if (opcode === 0x17) {
        // AUIPC
        setRd(this.pc + signExtend(BigInt(inst & 0xfffff000), 32));
      } else if (opcode === 0x6f) {
        // JAL
        const imm = (((inst >>> 31) & 1) << 20) | (((inst >>> 12) & 0xff) << 12) | (((inst >>> 20) & 1) << 11) | (((inst >>> 21) & 0x3ff) << 1);
        setRd(nextPc);
        nextPc = (this.pc + signExtend(imm, 21)) & MASK64;
      } else if (opcode === 0x67) {
        // JALR
        const imm = signExtend(inst >>> 20, 12);
        const target = (this.gpr[rs1] + imm) & ~1n & MASK64;
        setRd(nextPc);
        nextPc = target;
      } else if (opcode === 0x63) {
        // Branch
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
        // Loads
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
        // Stores
        const imm = (((inst >>> 25) & 0x7f) << 5) | ((inst >>> 7) & 0x1f);
        const addr = (this.gpr[rs1] + signExtend(imm, 12)) & MASK64;
        const v = this.gpr[rs2];
        this.cache.l1d_hits += 1;
        if (funct3 === 0) this.writeByte(addr, Number(v & 0xffn));
        else if (funct3 === 1) {
          this.writeByte(addr, Number(v & 0xffn));
          this.writeByte(addr + 1n, Number((v >> 8n) & 0xffn));
        } else if (funct3 === 2) {
          this.writeU32(addr, v);
        } else if (funct3 === 3) {
          this.writeU32(addr, v & MASK32);
          this.writeU32(addr + 4n, (v >> 32n) & MASK32);
        }
      } else if (opcode === 0x13) {
        // OP-IMM
        const imm = signExtend(inst >>> 20, 12);
        const a = this.gpr[rs1];
        const shamt = BigInt((inst >>> 20) & 0x3f);
        if (funct3 === 0) setRd(a + imm);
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
        // OP
        const a = this.gpr[rs1];
        const b = this.gpr[rs2];
        if (funct7 === 0x01) {
          if (funct3 === 0) setRd(a * b);
          else if (funct3 === 4) setRd(b === 0n ? MASK64 : toSigned64(a) / toSigned64(b));
          else if (funct3 === 6) setRd(b === 0n ? a : toSigned64(a) % toSigned64(b));
        } else if (funct3 === 0) setRd(funct7 === 0x20 ? a - b : a + b);
        else if (funct3 === 1) setRd(a << (b & 0x3fn));
        else if (funct3 === 2) setRd(toSigned64(a) < toSigned64(b) ? 1n : 0n);
        else if (funct3 === 3) setRd(a < b ? 1n : 0n);
        else if (funct3 === 4) setRd(a ^ b);
        else if (funct3 === 5) setRd(funct7 === 0x20 ? BigInt.asUintN(64, toSigned64(a) >> (b & 0x3fn)) : a >> (b & 0x3fn));
        else if (funct3 === 6) setRd(a | b);
        else if (funct3 === 7) setRd(a & b);
      } else if (opcode === 0x73) {
        if (funct3 === 0) {
          const sysImm = inst >>> 20;
          if (sysImm === 0x000) {
            // ECALL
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
            // EBREAK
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
            // MRET
            const mst = this.csrs.get("mstatus") || 0n;
            const mpp = Number((mst >> 11n) & 3n);
            this.priv = mpp === 1 ? "S" : mpp === 0 ? "U" : "M";
            nextPc = this.csrs.get("mepc") || nextPc;
          } else if (sysImm === 0x102) {
            // SRET
            this.priv = "U";
            nextPc = this.csrs.get("sepc") || nextPc;
          } else if ((sysImm >>> 5) === 0x09) {
            // SFENCE.VMA
            this.cache.tlb_misses += 1;
          }
        } else {
          // CSRRW / CSRRS / CSRRC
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
        if (stopOnBp && i > 0 && this.breakpoints.has(hexAddr(this.pc).toLowerCase())) {
          break;
        }
        const cont = this.stepOne();
        if (!cont) break;
        if (this.breakpoints.has(hexAddr(this.pc).toLowerCase())) {
          break;
        }
      }
    }

    handleUartRx(data) {
      const cmd = String(data).trim();
      this.uartTx += `${cmd}\n`;
      if (cmd === "help") {
        this.uartTx += "SimOS Built-in Commands: help | ps | mem | ticks | uname\nsimos$ ";
      } else if (cmd === "ps") {
        this.uartTx +=
          "PID  PRIV  STATE    PC          NAME\n" +
          "  0  M/S   READY    0x80000000  idle_hart0\n" +
          "  1  U     RUNNING  0x00400024  simos_shell\n" +
          "  2  U     SLEEP    0x00400110  virtio_worker\nsimos$ ";
      } else if (cmd === "mem") {
        this.uartTx +=
          "Physical DRAM : 0x80000000 - 0x88000000 (128 MiB)\n" +
          "Sv39 Root PPN : 0x80002 (PA 0x80002000, 4 Mapped Regions)\nsimos$ ";
      } else if (cmd === "ticks") {
        this.uartTx += `CLINT mtime cycles = ${this.cycles}, traps = ${this.trapLog.length}\nsimos$ `;
      } else if (cmd === "uname") {
        this.uartTx += "SimOS 1.0.0 riscv64 (Fudan SimCore Studio · OpenEuler Host Compatible)\nsimos$ ";
      } else if (cmd) {
        this.uartTx += `[uart0 rx] delivered '${cmd}' (${data.length} bytes) to guest RX FIFO\nsimos$ `;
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

    getStateJson() {
      const gpr = [];
      for (let i = 0; i < 32; i++) {
        gpr.push({ index: i, abi: ABI_NAMES[i], value: hex64(this.gpr[i]) });
      }
      const csr = KEY_CSRS.map((c) => ({
        name: c.name,
        addr: c.addr,
        value: hex64(this.csrs.get(c.name) || 0n)
      }));

      // Build disassembly window around registered instructions or current PC
      const disasm = [];
      const addrs = Array.from(this.disasmMeta.keys()).sort((a, b) => a - b);
      const pcNum = Number(this.pc & MASK32);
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
      } else {
        for (let i = 0; i < 16; i++) {
          const a = pcNum + i * 4;
          const w = this.readU32(BigInt(a));
          const pcStr = hexAddr(BigInt(a));
          disasm.push({
            pc: pcStr,
            raw: hex32(w),
            text: w === 0n ? "unimp" : `.word ${hex32(w)}`,
            is_pc: i === 0,
            has_bp: this.breakpoints.has(pcStr.toLowerCase())
          });
        }
      }

      return {
        pc: hexAddr(this.pc),
        priv_mode: this.priv,
        cycles: this.cycles,
        instret: this.instret,
        halted: this.halted,
        exit_code: this.exitCode,
        gpr,
        csr,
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
      for (let i = 0; i < count; i++) {
        bytes.push(this.readByte(base + BigInt(i)));
      }
      return { base: hexAddr(base), bytes };
    }

    getPageTableJson() {
      const satp = this.csrs.get("satp") || 0n;
      const modeVal = Number((satp >> 60n) & 0xfn);
      const ppn = satp & 0xfffffffffffn;
      if (modeVal === 8) {
        return {
          satp: hex64(satp),
          mode: "Sv39",
          root_ppn: "0x" + ppn.toString(16),
          mappings: [
            {
              va_start: "0x0000000010000000",
              pa_start: "0x0000000010000000",
              size_kb: 4,
              flags: "DAG--WRV",
              level: 0
            },
            {
              va_start: "0x0000000010001000",
              pa_start: "0x0000000010001000",
              size_kb: 4,
              flags: "DAG--WRV",
              level: 0
            },
            {
              va_start: "0x0000000000400000",
              pa_start: "0x0000000080010000",
              size_kb: 4,
              flags: "DAGUXWRV",
              level: 0
            },
            {
              va_start: "0x0000000080000000",
              pa_start: "0x0000000080000000",
              size_kb: 2048,
              flags: "DAG-XWRV",
              level: 1
            },
            {
              va_start: "0xffffffff80000000",
              pa_start: "0x0000000080000000",
              size_kb: 2048,
              flags: "DAG-XWRV",
              level: 1
            }
          ]
        };
      }
      return {
        satp: hex64(satp),
        mode: "Bare",
        root_ppn: "0x" + ppn.toString(16),
        mappings: []
      };
    }
  }

  // --------------------------------------------------------------------------
  // Application State
  // --------------------------------------------------------------------------
  const offlineSim = new OfflineSimEngine();

  const app = {
    online: false,
    labs: OFFLINE_LABS.slice(),
    currentLabId: "lab4_multitask_simos",
    state: null,
    pageTable: null,
    memory: null,
    memBaseAddr: "0x80000000",
    memLen: 256,

    // Diff & Highlight tracking
    prevGprValues: new Map(),
    prevCsrValues: new Map(),
    changedGprs: new Set(),
    changedCsrs: new Set(),

    // UI Preferences
    regView: "all",       // "all" | "gpr" | "csr"
    regHex: true,
    regNonZeroOnly: false,
    trapFilter: "all",
    uartPhosphor: "green",
    uartClearedLen: 0,
    asmErrorLine: null,
    lastTranslatedPa: "0x80000000",

    // Auto-Play Timer
    autoPlayTimer: null,
    autoPlayHz: 8,
    busy: false
  };

  // --------------------------------------------------------------------------
  // DOM Element Cache
  // --------------------------------------------------------------------------
  const $ = (id) => document.getElementById(id);

  // --------------------------------------------------------------------------
  // Backend HTTP JSON API Client (Exact Contract + Clean Fallback)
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
      const res = await fetch(path, { ...options, headers, signal: ctrl.signal });
      return res;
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

  async function initConnection() {
    try {
      const [stateRes, labsRes] = await Promise.all([
        apiFetch("/api/state", {}, 2500),
        apiFetch("/api/labs", {}, 2500)
      ]);
      if (!stateRes.ok) throw new Error(`HTTP ${stateRes.status}`);
      const stateJson = await stateRes.json();
      let labsJson = OFFLINE_LABS;
      if (labsRes.ok) {
        const parsedLabs = await labsRes.json();
        if (Array.isArray(parsedLabs) && parsedLabs.length > 0) {
          labsJson = parsedLabs;
        }
      }
      setConnectionStatus(true);
      app.labs = labsJson;
      app.currentLabId = labsJson[0].id;
      populateLabSelect();
      applyNewState(stateJson, false);
      loadLabGuideAndEditor(app.currentLabId, true);
      await Promise.all([refreshPageTable(), refreshMemory(app.memBaseAddr, app.memLen)]);
    } catch {
      setConnectionStatus(false);
      app.labs = OFFLINE_LABS.slice();
      app.currentLabId = offlineSim.currentLabId;
      populateLabSelect();
      applyNewState(offlineSim.getStateJson(), false);
      loadLabGuideAndEditor(app.currentLabId, true);
      await Promise.all([refreshPageTable(), refreshMemory(app.memBaseAddr, app.memLen)]);
    }
  }

  async function actionStep(count) {
    if (app.busy) return;
    app.busy = true;
    try {
      if (app.online) {
        const res = await apiFetch("/api/step", {
          method: "POST",
          body: JSON.stringify({ count })
        });
        if (res.ok) {
          const st = await res.json();
          applyNewState(st, true);
          await refreshAuxPanelsAfterExec();
          return;
        }
      } else {
        offlineSim.stepMany(count, count > 1);
        applyNewState(offlineSim.getStateJson(), true);
        await refreshAuxPanelsAfterExec();
      }
    } catch {
      setConnectionStatus(false);
      offlineSim.stepMany(count, count > 1);
      applyNewState(offlineSim.getStateJson(), true);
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
          "/api/run",
          {
            method: "POST",
            body: JSON.stringify({ max_steps: 50000 })
          },
          15000
        );
        if (res.ok) {
          const st = await res.json();
          applyNewState(st, true);
          await refreshAuxPanelsAfterExec();
          return;
        }
      } else {
        offlineSim.stepMany(50000, true);
        applyNewState(offlineSim.getStateJson(), true);
        await refreshAuxPanelsAfterExec();
      }
    } catch {
      setConnectionStatus(false);
      offlineSim.stepMany(50000, true);
      applyNewState(offlineSim.getStateJson(), true);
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
        const res = await apiFetch("/api/reset", {
          method: "POST",
          body: JSON.stringify({})
        });
        if (res.ok) {
          const st = await res.json();
          applyNewState(st, false);
          await Promise.all([refreshPageTable(), refreshMemory(app.memBaseAddr, app.memLen)]);
          return;
        }
      }
      offlineSim.assembleAndLoad(offlineSim.sourceText, true);
      applyNewState(offlineSim.getStateJson(), false);
      await Promise.all([refreshPageTable(), refreshMemory(app.memBaseAddr, app.memLen)]);
    } catch {
      setConnectionStatus(false);
      offlineSim.assembleAndLoad(offlineSim.sourceText, true);
      applyNewState(offlineSim.getStateJson(), false);
      await Promise.all([refreshPageTable(), refreshMemory(app.memBaseAddr, app.memLen)]);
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
        const res = await apiFetch("/api/load_lab", {
          method: "POST",
          body: JSON.stringify({ id: labId })
        });
        if (res.ok) {
          const st = await res.json();
          applyNewState(st, false);
          await Promise.all([refreshPageTable(), refreshMemory("0x80000000", app.memLen)]);
          return;
        }
      }
      offlineSim.bootPreset(labId, false);
      applyNewState(offlineSim.getStateJson(), false);
      await Promise.all([refreshPageTable(), refreshMemory("0x80000000", app.memLen)]);
    } catch {
      setConnectionStatus(false);
      offlineSim.bootPreset(labId, false);
      applyNewState(offlineSim.getStateJson(), false);
      await Promise.all([refreshPageTable(), refreshMemory("0x80000000", app.memLen)]);
    }
  }

  async function actionAssemble(source) {
    stopAutoPlay();
    app.uartClearedLen = 0;
    try {
      if (app.online) {
        const res = await apiFetch("/api/assemble", {
          method: "POST",
          body: JSON.stringify({ source })
        });
        if (res.ok) {
          const st = await res.json();
          showAsmBanner("success", `✓ 双遍汇编成功！机器码已加载至物理内存 0x80000000（共 ${st.disasm ? st.disasm.length : 0} 条反汇编窗口指令），可切换至「反汇编与断点调试」单步观察。`);
          applyNewState(st, false);
          await Promise.all([refreshPageTable(), refreshMemory("0x80000000", app.memLen)]);
          return;
        }
        // HTTP 400 or other assembly diagnostic error from backend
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

      // Offline assembler execution
      const result = offlineSim.assembleAndLoad(source, false);
      if (result.error) {
        showAsmBanner("error", `✗ 汇编语法/语义错误:\n${result.error}`);
      } else {
        const st = offlineSim.getStateJson();
        showAsmBanner("success", `✓ 离线汇编成功！已编码 ${st.disasm.length} 条 RV64 指令并加载至 0x80000000。`);
        applyNewState(st, false);
        await Promise.all([refreshPageTable(), refreshMemory("0x80000000", app.memLen)]);
      }
    } catch {
      setConnectionStatus(false);
      const result = offlineSim.assembleAndLoad(source, false);
      if (result.error) {
        showAsmBanner("error", `✗ 汇编语法/语义错误:\n${result.error}`);
      } else {
        const st = offlineSim.getStateJson();
        showAsmBanner("success", `✓ 离线汇编成功！已加载至 0x80000000。`);
        applyNewState(st, false);
        await Promise.all([refreshPageTable(), refreshMemory("0x80000000", app.memLen)]);
      }
    }
  }

  async function actionUartRx(rawText) {
    const payload = rawText.endsWith("\n") ? rawText : rawText + "\n";
    try {
      if (app.online) {
        const res = await apiFetch("/api/uart_rx", {
          method: "POST",
          body: JSON.stringify({ data: payload })
        });
        if (res.ok) {
          const st = await res.json();
          applyNewState(st, true);
          return;
        }
      }
      offlineSim.handleUartRx(payload);
      applyNewState(offlineSim.getStateJson(), true);
    } catch {
      setConnectionStatus(false);
      offlineSim.handleUartRx(payload);
      applyNewState(offlineSim.getStateJson(), true);
    }
  }

  async function actionToggleBreakpoint(pcHex, enabled) {
    try {
      if (app.online) {
        const res = await apiFetch("/api/breakpoint", {
          method: "POST",
          body: JSON.stringify({ pc: pcHex, enabled })
        });
        if (res.ok) {
          const st = await res.json();
          applyNewState(st, false);
          return;
        }
      }
      const key = hexAddr(parseHex64(pcHex)).toLowerCase();
      if (enabled) offlineSim.breakpoints.add(key);
      else offlineSim.breakpoints.delete(key);
      applyNewState(offlineSim.getStateJson(), false);
    } catch {
      setConnectionStatus(false);
      const key = hexAddr(parseHex64(pcHex)).toLowerCase();
      if (enabled) offlineSim.breakpoints.add(key);
      else offlineSim.breakpoints.delete(key);
      applyNewState(offlineSim.getStateJson(), false);
    }
  }

  async function refreshPageTable() {
    try {
      if (app.online) {
        const res = await apiFetch("/api/pagetable");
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
        const q = `/api/memory?addr=${encodeURIComponent(cleanAddr)}&len=${app.memLen}`;
        const res = await apiFetch(q);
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

  async function refreshAuxPanelsAfterExec() {
    const activeCenter = document.querySelector('.pane-center .tab-panel.active');
    if (!activeCenter) return;
    if (activeCenter.id === "tabSv39") {
      await refreshPageTable();
    } else if (activeCenter.id === "tabMemory") {
      await refreshMemory(app.memBaseAddr, app.memLen);
    }
  }

  // --------------------------------------------------------------------------
  // State Application & Step Diff Computation
  // --------------------------------------------------------------------------
  function applyNewState(newState, trackChanges) {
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

    if (newState.halted && app.autoPlayTimer) {
      stopAutoPlay();
    }

    renderTopTelemetry();
    renderDisassembly(trackChanges);
    renderRegisters();
    renderUartTerminal();
    renderProfiler();
    renderTrapLog();
    if (app.memory) renderMemoryHex();
  }

  // --------------------------------------------------------------------------
  // UI Renderers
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
      $("asmEditor").value = lab.source;
      $("asmTemplateSelect").value = "current_lab";
      app.asmErrorLine = null;
      updateAsmLineNumbers();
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

  // Syntax-highlight a single RV64 disassembly line safely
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
      /\b(zero|ra|sp|gp|tp|fp|t[0-6]|s(?:1[01]|[0-9])|a[0-7]|x(?:3[01]|[12]?[0-9])|mstatus|sstatus|mtvec|stvec|mepc|sepc|mcause|scause|satp|mie|mip|medeleg|mideleg)\b|(-?0x[0-9a-fA-F]+|-?\b\d+\b)/g,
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

    if (autoScrollPc) {
      scrollToActivePc(false);
    }
  }

  function scrollToActivePc(smooth = true) {
    const activeRow = document.querySelector("#disasmList .disasm-row.is-pc");
    if (activeRow) {
      activeRow.scrollIntoView({ block: "nearest", behavior: smooth ? "smooth" : "auto" });
    }
  }

  // Decode key Privileged CSR bitfields for OS teaching clarity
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
      const mode = Number(valBig & 3n) === 1 ? "Vectored" : "Direct";
      return mode;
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
    if (app.regHex) return hex64(valBig);
    return toSigned64(valBig).toString(10);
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

    // 32 GPRs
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
        `<div class="gpr-item${changedCls}${zeroCls}" data-reg-val="${hex64(valBig)}" title="x${i} (${abi}) = ${hex64(valBig)} | 有符号十进制: ${toSigned64(valBig)}（点击送入虚存/内存检视）">` +
          `<span class="gpr-name"><span class="gpr-idx">x${i}</span><span class="gpr-abi${abiCls}">${escapeHtml(abi)}</span></span>` +
          `<span class="gpr-val">${escapeHtml(formatRegValue(valBig))}</span>` +
        `</div>`
      );
    }
    $("gprGrid").innerHTML = gprHtml.length
      ? gprHtml.join("")
      : `<div class="empty-hint" style="grid-column:1/-1">所有寄存器当前均为 0</div>`;

    // Privileged CSRs (ensure all 11 required CSRs + any extra backend CSRs appear)
    const csrIncoming = Array.isArray(st.csr) ? st.csr : [];
    const csrMap = new Map(csrIncoming.map((c) => [c.name, c]));
    const mergedCsrs = [];
    const seen = new Set();
    for (const k of KEY_CSRS) {
      const found = csrMap.get(k.name);
      mergedCsrs.push(found || { name: k.name, addr: k.addr, value: "0x0000000000000000" });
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
    $("csrList").innerHTML = csrHtml.length
      ? csrHtml.join("")
      : `<div class="empty-hint">无非零特权 CSR</div>`;
  }

  function renderUartTerminal() {
    const st = app.state;
    const fullTx = st && typeof st.uart_tx === "string" ? st.uart_tx : "";
    if (fullTx.length < app.uartClearedLen) {
      app.uartClearedLen = 0;
    }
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
    const ipc = cycles > 0 ? (instret / cycles).toFixed(2) : "0.00";
    $("ipcBadge").textContent = `IPC ${ipc}`;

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

    // M / S / U Privilege Cycle Ring & Stacked Bar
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

    const circum = 2 * Math.PI * 32; // ~201.06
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
    if (vaBig >= 0xffffffff00000000n) return "高半核直接映射区";
    if (paBig >= 0x10000000n && paBig < 0x10010000n) return "MMIO 外设映射 (UART/VirtIO)";
    if (paBig >= 0x02000000n && paBig < 0x10000000n) return "中断控制器 (CLINT/PLIC)";
    if (vaBig === paBig && vaBig >= 0x80000000n) return "内核恒等映射 (DRAM)";
    return "S态内核虚存段";
  }

  function renderSv39Visualizer() {
    const pt = app.pageTable || { satp: "0x0", mode: "Bare", root_ppn: "0x0", mappings: [] };
    const satpBig = parseHex64(pt.satp);
    const rootPpnBig = parseHex64(pt.root_ppn);
    const rootPaBig = rootPpnBig << 12n;
    const isSv39 = String(pt.mode || "").toLowerCase() === "sv39";

    $("sv39SatpVal").textContent = hex64(satpBig);
    const modeBadge = $("sv39ModeBadge");
    if (isSv39) {
      modeBadge.className = "mode-pill sv39";
      modeBadge.textContent = "Sv39 (三级页表已启用)";
    } else {
      modeBadge.className = "mode-pill bare";
      modeBadge.textContent = `${pt.mode || "Bare"} (物理地址直连)`;
    }
    $("sv39RootPpn").textContent = `0x${rootPpnBig.toString(16)} (PA ${hexAddr(rootPaBig)})`;

    const mappings = Array.isArray(pt.mappings) ? pt.mappings : [];
    $("ptMappingCount").textContent = `${mappings.length} 条映射`;

    // Render mappings table
    const tbody = $("ptMappingsBody");
    if (mappings.length === 0) {
      tbody.innerHTML = `<tr><td colspan="6" class="empty-hint">当前处于 Bare 直连模式或页表为空（切换到 Lab 3 / Lab 4 可检视完整 Sv39 三级页表映射）</td></tr>`;
    } else {
      const rows = [];
      for (const m of mappings) {
        const vaStart = parseHex64(m.va_start);
        const paStart = parseHex64(m.pa_start);
        const sizeKb = Number(m.size_kb || 4);
        const level = Number(m.level ?? (sizeKb >= 1048576 ? 2 : sizeKb >= 2048 ? 1 : 0));
        const sizeLabel =
          sizeKb >= 1048576
            ? `${sizeKb / 1048576} GiB (L2 大页)`
            : sizeKb >= 1024
            ? `${sizeKb / 1024} MiB (L${level} 大页)`
            : `${sizeKb} KiB (L${level})`;

        const flagLetters = ["D", "A", "G", "U", "X", "W", "R", "V"]
          .map((ch) =>
            hasPteFlag(m.flags, ch)
              ? `<span class="flag-on">${ch}</span>`
              : `<span class="flag-off">-</span>`
          )
          .join("");

        rows.push(
          `<tr data-map-va="${hexAddr(vaStart)}">` +
            `<td>${hexAddr(vaStart)}</td>` +
            `<td>${hexAddr(paStart)}</td>` +
            `<td>${escapeHtml(sizeLabel)}</td>` +
            `<td class="flag-str">${flagLetters}</td>` +
            `<td>${escapeHtml(describeSemanticRegion(vaStart, paStart, m.flags))}</td>` +
            `<td><button class="chip-btn btn-use-va" data-va="${hexAddr(vaStart)}">拆解此 VA</button></td>` +
          `</tr>`
        );
      }
      tbody.innerHTML = rows.join("");
    }

    updateSv39Calculator();
  }

  function updateSv39Calculator() {
    const pt = app.pageTable || { satp: "0x0", mode: "Bare", root_ppn: "0x0", mappings: [] };
    const vaBig = parseHex64($("vaInput").value);

    // Extract Sv39 fields using exact 64-bit BigInt shifts
    const offset = Number(vaBig & 0xfffn);
    const vpn0 = Number((vaBig >> 12n) & 0x1ffn);
    const vpn1 = Number((vaBig >> 21n) & 0x1ffn);
    const vpn2 = Number((vaBig >> 30n) & 0x1ffn);
    const bit38 = (vaBig >> 38n) & 1n;
    const signBits = (vaBig >> 39n) & 0x1ffffffn;
    const isCanonical = bit38 === 0n ? signBits === 0n : signBits === 0x1ffffffn;

    const canonBadge = $("vaCanonicalBadge");
    if (isCanonical) {
      canonBadge.className = "canon-badge ok";
      canonBadge.textContent = `✓ Canonical 规范地址 (Bit38=${bit38})`;
    } else {
      canonBadge.className = "canon-badge bad";
      canonBadge.textContent = "⚠ 非规范地址 (Bits[63:39] ≠ Bit38 → Page Fault)";
    }

    $("bitsSignHex").textContent = "0x" + signBits.toString(16).padStart(7, "0");
    $("bitsSignNote").textContent = isCanonical ? `符号扩展 = ${bit38}` : "符号扩展违例!";

    $("bitsVpn2Hex").textContent = `0x${vpn2.toString(16).padStart(3, "0")} (#${vpn2})`;
    $("bitsVpn2Bin").textContent = vpn2.toString(2).padStart(9, "0");

    $("bitsVpn1Hex").textContent = `0x${vpn1.toString(16).padStart(3, "0")} (#${vpn1})`;
    $("bitsVpn1Bin").textContent = vpn1.toString(2).padStart(9, "0");

    $("bitsVpn0Hex").textContent = `0x${vpn0.toString(16).padStart(3, "0")} (#${vpn0})`;
    $("bitsVpn0Bin").textContent = vpn0.toString(2).padStart(9, "0");

    $("bitsOffsetHex").textContent = `0x${offset.toString(16).padStart(3, "0")} (+${offset})`;
    $("bitsOffsetBin").textContent = offset.toString(2).padStart(12, "0");

    // Match against active page table mappings
    const mappings = Array.isArray(pt.mappings) ? pt.mappings : [];
    let matched = null;
    for (const m of mappings) {
      const start = parseHex64(m.va_start);
      const sizeBytes = BigInt(Number(m.size_kb || 4)) * 1024n;
      const end = start + sizeBytes;
      if (vaBig >= start && vaBig < end) {
        matched = { ...m, start, sizeBytes };
        break;
      }
    }

    // Highlight matching row in table
    document.querySelectorAll("#ptMappingsBody tr").forEach((tr) => {
      const rowVa = tr.getAttribute("data-map-va");
      tr.classList.toggle("selected-map", Boolean(matched && parseHex64(rowVa) === matched.start));
    });

    const rootPpn = parseHex64(pt.root_ppn);
    const l2PtePa = (rootPpn << 12n) + BigInt(vpn2 * 8);
    const isSv39 = String(pt.mode || "").toLowerCase() === "sv39";
    const pipeline = $("ptWalkPipeline");

    let activeFlags = "";
    if (!isSv39) {
      app.lastTranslatedPa = hexAddr(vaBig);
      activeFlags = "DAGUXWRV";
      pipeline.innerHTML =
        `<div class="walk-node"><span class="walk-step-k">MMU 模式</span><span class="walk-step-v mono">satp.MODE = Bare</span><span class="walk-step-sub">分页未开启，跳过三级查表</span></div>` +
        `<span class="walk-arrow">⇒</span>` +
        `<div class="walk-node leaf-hit"><span class="walk-step-k">输出物理地址 (PA = VA)</span><span class="walk-step-v mono">${hexAddr(vaBig)}</span><span class="walk-step-sub">全物理内存直通访问</span></div>`;
    } else if (!isCanonical) {
      pipeline.innerHTML =
        `<div class="walk-node fault"><span class="walk-step-k">规范性硬件检查失败</span><span class="walk-step-v mono">Page Fault (非规范 VA)</span><span class="walk-step-sub">Sv39 要求 Bits[63:39] 全等于 Bit[38]</span></div>`;
    } else if (matched) {
      const paTranslated = matched.pa_start ? (parseHex64(matched.pa_start) + (vaBig - matched.start)) : vaBig;
      app.lastTranslatedPa = hexAddr(paTranslated);
      activeFlags = matched.flags || "V";
      const lvl = Number(matched.level ?? (Number(matched.size_kb) >= 1048576 ? 2 : Number(matched.size_kb) >= 2048 ? 1 : 0));

      pipeline.innerHTML =
        `<div class="walk-node${lvl === 2 ? " leaf-hit" : ""}">` +
          `<span class="walk-step-k">L2 根页表 [VPN2=${vpn2}]</span>` +
          `<span class="walk-step-v mono">@${hexAddr(l2PtePa)}</span>` +
          `<span class="walk-step-sub">${lvl === 2 ? "命中 1GiB 大页叶节点" : "指向下一级 L1 页表"}</span>` +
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
      pipeline.innerHTML =
        `<div class="walk-node"><span class="walk-step-k">L2 根页表 [VPN2=${vpn2}]</span><span class="walk-step-v mono">@${hexAddr(l2PtePa)}</span><span class="walk-step-sub">从 satp.PPN 发起遍历</span></div>` +
        `<span class="walk-arrow">→</span>` +
        `<div class="walk-node fault"><span class="walk-step-k">PTE.V = 0 (未映射区域)</span><span class="walk-step-v mono">触发 Sv39 Page Fault 缺页异常</span><span class="walk-step-sub">scause = 12/13/15, stval = ${hexAddr(vaBig)}</span></div>`;
    }

    // Render PTE Flags Matrix (D A G U X W R V)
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
  // Physical Memory Hex + ASCII Inspector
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

        byteSpans.push(
          `<span class="${cls}" data-idx="${idx}" data-pa="${hexAddr(cellAddr)}">${b.toString(16).padStart(2, "0").toUpperCase()}</span>`
        );

        if (b >= 0x20 && b <= 0x7e) {
          asciiChars.push(escapeHtml(String.fromCharCode(b)));
        } else {
          asciiChars.push(`<span class="non-print">.</span>`);
        }
      }

      rows.push(
        `<div class="hex-row">` +
          `<span class="hex-addr">${hexAddr(rowAddr)}</span>` +
          `<span class="hex-bytes">${byteSpans.join("")}</span>` +
          `<span class="hex-ascii">${asciiChars.join("")}</span>` +
        `</div>`
      );
    }

    container.innerHTML = rows.join("");
  }

  // --------------------------------------------------------------------------
  // Trap / Interrupt / Syscall Lifecycle Timeline
  // --------------------------------------------------------------------------
  function renderTrapLog() {
    const st = app.state;
    const logs = st && Array.isArray(st.trap_log) ? st.trap_log : [];

    $("trapCountBadge").textContent = String(logs.length);
    $("trapSummaryText").textContent = `共捕获 ${logs.length} 次陷入事件`;

    // Update hardware pipeline card with latest trap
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
      tbody.innerHTML = `<tr><td colspan="7" class="empty-hint">暂无匹配的异常/中断记录（单步或运行含 ecall / 时钟中断的实验即可捕获生命周期轨迹）</td></tr>`;
      return;
    }

    // Show newest traps at top or chronological with index
    const rows = filtered.map((t, i) => {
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
          `<td><span class="epc-link" data-epc="${epcClean}" title="点击在虚存与内存中定位 EPC">${epcClean}</span></td>` +
          `<td>${hexAddr(parseHex64(t.tval))}</td>` +
          `<td><span class="priv-badge ${privCls}">${escapeHtml(priv)}-Mode</span></td>` +
        `</tr>`
      );
    });
    tbody.innerHTML = rows.join("");
  }

  // --------------------------------------------------------------------------
  // Assembly Editor Helpers
  // --------------------------------------------------------------------------
  function updateAsmLineNumbers() {
    const editor = $("asmEditor");
    const linesCount = editor.value.split("\n").length;
    $("asmStats").textContent = `${linesCount} 行 · ${editor.value.length} 字符`;

    const nums = [];
    for (let i = 1; i <= linesCount; i++) {
      if (app.asmErrorLine === i) {
        nums.push(`<span class="err-line">${i}</span>`);
      } else {
        nums.push(`${i}`);
      }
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
      if (m) {
        app.asmErrorLine = Number(m[1] || m[2] || m[3]);
      }
    }
    updateAsmLineNumbers();
  }

  function hideAsmBanner() {
    $("asmBanner").classList.add("hidden");
    app.asmErrorLine = null;
    updateAsmLineNumbers();
  }

  // --------------------------------------------------------------------------
  // Auto-Play Engine
  // --------------------------------------------------------------------------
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
      if (!app.busy) {
        actionStep(1);
      }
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

  // --------------------------------------------------------------------------
  // Theme Management
  // --------------------------------------------------------------------------
  function applyTheme(theme) {
    document.documentElement.setAttribute("data-theme", theme);
    $("themeIcon").textContent = theme === "light" ? "☾" : "☀";
    try {
      localStorage.setItem("simcore_theme", theme);
    } catch {
      // Ignore storage errors in strict sandboxed file:// contexts
    }
  }

  // --------------------------------------------------------------------------
  // Tab Switching & Event Wiring
  // --------------------------------------------------------------------------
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
    else if (targetId === "tabMemory") refreshMemory(app.memBaseAddr, app.memLen);
  }

  function bindEvents() {
    // Theme init & toggle
    let savedTheme = "dark";
    try {
      savedTheme = localStorage.getItem("simcore_theme") || "dark";
    } catch {
      savedTheme = "dark";
    }
    applyTheme(savedTheme);

    $("btnThemeToggle").addEventListener("click", () => {
      const cur = document.documentElement.getAttribute("data-theme") || "dark";
      applyTheme(cur === "dark" ? "light" : "dark");
    });

    // Reconnect button
    $("btnReconnect").addEventListener("click", () => {
      stopAutoPlay();
      initConnection();
    });

    // Lab selector & guide strip
    $("labSelect").addEventListener("change", (e) => {
      actionLoadLab(e.target.value);
    });
    $("btnToggleLabInfo").addEventListener("click", () => {
      $("labGuideBar").classList.toggle("hidden");
    });
    $("btnCloseLabGuide").addEventListener("click", () => {
      $("labGuideBar").classList.add("hidden");
    });
    $("btnOpenAsmFromGuide").addEventListener("click", () => {
      switchTab("left", "tabAsmEditor");
      $("asmEditor").focus();
    });

    // Execution controls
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
      const bpItems = app.state.disasm.filter((d) => d.has_bp);
      for (const item of bpItems) {
        await actionToggleBreakpoint(item.pc, false);
      }
    });

    $("disasmList").addEventListener("click", (e) => {
      const gutter = e.target.closest(".bp-gutter");
      if (gutter) {
        const row = gutter.closest(".disasm-row");
        if (row) {
          const pc = row.getAttribute("data-pc");
          const hasBp = row.getAttribute("data-bp") === "1";
          actionToggleBreakpoint(pc, !hasBp);
        }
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

    // Live Assembly Editor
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

    $("btnAssembleLoad").addEventListener("click", () => {
      actionAssemble(asmEditor.value);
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
        if (src === "pc") {
          $("vaInput").value = hexAddr(parseHex64(app.state.pc));
        } else if (src === "sp" && app.state.gpr && app.state.gpr[2]) {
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

    // Memory Hex Inspector interactions
    $("btnReadMem").addEventListener("click", () => {
      refreshMemory($("memAddrInput").value, $("memLenSelect").value);
    });
    $("memAddrInput").addEventListener("keydown", (e) => {
      if (e.key === "Enter") refreshMemory($("memAddrInput").value, $("memLenSelect").value);
    });
    $("memLenSelect").addEventListener("change", () => {
      refreshMemory($("memAddrInput").value, $("memLenSelect").value);
    });
    $("btnMemPrev").addEventListener("click", () => {
      const base = parseHex64(app.memBaseAddr);
      const step = BigInt(app.memLen);
      const next = base >= step ? base - step : 0n;
      refreshMemory(hexAddr(next), app.memLen);
    });
    $("btnMemNext").addEventListener("click", () => {
      const base = parseHex64(app.memBaseAddr);
      refreshMemory(hexAddr(base + BigInt(app.memLen)), app.memLen);
    });

    document.querySelectorAll(".mem-jump").forEach((btn) => {
      btn.addEventListener("click", () => {
        const fixed = btn.getAttribute("data-addr");
        const src = btn.getAttribute("data-source");
        if (fixed) {
          refreshMemory(fixed, app.memLen);
        } else if (src === "pc" && app.state) {
          const aligned = parseHex64(app.state.pc) & ~0xfn;
          refreshMemory(hexAddr(aligned), app.memLen);
        } else if (src === "sp" && app.state && app.state.gpr && app.state.gpr[2]) {
          const spVal = parseHex64(app.state.gpr[2].value);
          const aligned = spVal >= 64n ? (spVal - 64n) & ~0xfn : 0n;
          refreshMemory(hexAddr(aligned), app.memLen);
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
      const w0 = bytes[alignedIdx] ?? 0;
      const w1 = bytes[alignedIdx + 1] ?? 0;
      const w2 = bytes[alignedIdx + 2] ?? 0;
      const w3 = bytes[alignedIdx + 3] ?? 0;
      const u32 = ((w0 | (w1 << 8) | (w2 << 16) | (w3 << 24)) >>> 0).toString(16).padStart(8, "0");
      const ch = b >= 0x20 && b <= 0x7e ? `'${String.fromCharCode(b)}'` : "非打印字符";
      $("hexInspectorFooter").textContent =
        `PA ${pa} | Byte: 0x${b.toString(16).padStart(2, "0").toUpperCase()} (${b} / 0b${b.toString(2).padStart(8, "0")}) ${ch} | 对齐 32-bit LE Word: 0x${u32}`;
    });

    // Trap Timeline Filter & EPC Click
    $("trapFilterGroup").addEventListener("click", (e) => {
      const btn = e.target.closest("[data-trap-filter]");
      if (!btn) return;
      app.trapFilter = btn.getAttribute("data-trap-filter");
      document.querySelectorAll("#trapFilterGroup .chip-btn").forEach((b) => {
        b.classList.toggle("active", b === btn);
      });
      renderTrapLog();
    });

    $("trapTableBody").addEventListener("click", (e) => {
      const epcEl = e.target.closest(".epc-link");
      if (!epcEl) return;
      const epc = epcEl.getAttribute("data-epc");
      $("vaInput").value = epc;
      switchTab("center", "tabSv39");
      updateSv39Calculator();
    });

    // Register View Controls & Click-to-Inspect
    $("regViewTabs").addEventListener("click", (e) => {
      const btn = e.target.closest("[data-reg-view]");
      if (!btn) return;
      app.regView = btn.getAttribute("data-reg-view");
      document.querySelectorAll("#regViewTabs .seg-btn").forEach((b) => {
        b.classList.toggle("active", b === btn);
      });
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
      const val = item.getAttribute("data-reg-val");
      $("vaInput").value = hexAddr(parseHex64(val));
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
      btn.addEventListener("click", () => {
        actionUartRx(btn.getAttribute("data-cmd"));
      });
    });

    // Global F10 single-step keyboard shortcut
    window.addEventListener("keydown", (e) => {
      if (e.key === "F10") {
        e.preventDefault();
        stopAutoPlay();
        actionStep(1);
      }
    });
  }

  // --------------------------------------------------------------------------
  // Bootstrap
  // --------------------------------------------------------------------------
  document.addEventListener("DOMContentLoaded", () => {
    bindEvents();
    initConnection();
  });
})();
