//! 内置十阶 RISC-V 汇编教学实验目录模块 / Built-in OS & Architecture Labs Catalog
//!
//! 将仓库 `labs/lab1_hello_uart` 至 `labs/lab7_branch_locality` 以及高阶扩展实验 `labs/lab9_rva23_sstc`、
//! `labs/lab10_cow_demand_paging`、`labs/lab11_sv48_virtio_rng` 的教学微内核汇编源码（`kernel.S`）与评测元数据在编译期嵌入二进制中，
//! 供 `simcore-cli`（`simcore lab`、`simcore serve` `/api/labs`）在任意工作目录下零外部文件依赖直接加载与自动评分。

use crate::assembler::{assemble, AsmError, AssembledProgram};

/// 单个内置教学实验的完整规格描述与内嵌源码。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabSpec {
    /// 实验唯一标识符（与 `labs/<id>/` 目录名一致）
    pub id: &'static str,
    /// 实验序号（`1..=7`, `9..=11`；第 8 阶为 SysC 高级语言实验 `lab8_sysc_shell`）
    pub number: u8,
    /// 实验展示标题
    pub title: &'static str,
    /// 实验知识域分类标签
    pub category: &'static str,
    /// 实验核心内容与教学目标简介
    pub description: &'static str,
    /// 仓库内相对源码路径（如 `"labs/lab1_hello_uart/kernel.S"`）
    pub path: &'static str,
    /// 编译期内嵌的 `kernel.S` 完整汇编源码
    pub source: &'static str,
    /// 自动评测器判定通关所需的 UART 输出子串
    pub expected_uart: &'static str,
    /// 实验运行所需的最小硬件线程（Hart）数（Lab 6 SMP 为 `2`，其余为 `1`）
    pub required_harts: usize,
    /// 自动评测推荐的最大模拟周期上限
    pub max_cycles: u64,
}

impl LabSpec {
    /// 直接使用默认物理基址 `0x8000_0000` 汇编本实验内核源码并生成 ELF64 镜像。
    pub fn assemble(&self) -> Result<AssembledProgram, AsmError> {
        assemble(self.source)
    }
}

/// 返回按课程进阶顺序排列的全部 10 个内置 RISC-V 操作系统与体系结构汇编教学实验（`lab1..lab7, lab9..lab11`）。
pub fn builtin_asm_labs() -> Vec<LabSpec> {
    vec![
        LabSpec {
            id: "lab1_hello_uart",
            number: 1,
            title: "Lab 1: 裸机启动与 NS16550A 串口驱动",
            category: "体系结构 / 设备驱动",
            description: "初始化裸机内核栈帧，通过 MMIO (0x10000000) 轮询 NS16550A LSR 状态位输出启动横幅，并通过 SimSBI SRST 优雅停机。",
            path: "labs/lab1_hello_uart/kernel.S",
            source: include_str!("../../../labs/lab1_hello_uart/kernel.S"),
            expected_uart: "[PASS] Lab1: Hello UART16550A from SimCore!",
            required_harts: 1,
            max_cycles: 50_000,
        },
        LabSpec {
            id: "lab2_trap_timer",
            number: 2,
            title: "Lab 2: M/S 特权级切换、异常委托与 CLINT 时钟中断",
            category: "特权架构 / 中断机制",
            description: "配置 mtvec/stvec 与 medeleg/mideleg，编程 CLINT mtimecmp 响应 3 次周期性时钟中断，并完成 S/U 态跨特权级 ecall 往返验证。",
            path: "labs/lab2_trap_timer/kernel.S",
            source: include_str!("../../../labs/lab2_trap_timer/kernel.S"),
            expected_uart: "[PASS] Lab2: Timer IRQ x3 & Trap Delegation Verified!",
            required_harts: 1,
            max_cycles: 100_000,
        },
        LabSpec {
            id: "lab3_sv39_paging",
            number: 3,
            title: "Lab 3: Sv39 三级页表构建与高半核虚拟内存激活",
            category: "虚拟内存 / MMU",
            description: "在 .bss 构建 4KB 对齐的三级 Sv39 页表，同时映射恒等地址、UART0 与高半核别名 0xFFFFFFC080000000，激活 satp(MODE=8) 并执行高地址跳转。",
            path: "labs/lab3_sv39_paging/kernel.S",
            source: include_str!("../../../labs/lab3_sv39_paging/kernel.S"),
            expected_uart: "[PASS] Lab3: Sv39 3-Level Page Table & High-VA Jump Verified!",
            required_harts: 1,
            max_cycles: 120_000,
        },
        LabSpec {
            id: "lab4_preempt_sched",
            number: 4,
            title: "Lab 4: SimOS 多任务进程调度器与系统调用网关",
            category: "操作系统内核 / 进程调度",
            description: "构建拥有独立用户栈/内核栈与 PCB 上下文帧的 SimOS 微内核，支持 sys_write/sys_yield/sys_exit 系统调用与抢占式多任务轮转调度。",
            path: "labs/lab4_preempt_sched/kernel.S",
            source: include_str!("../../../labs/lab4_preempt_sched/kernel.S"),
            expected_uart: "[PASS] Lab4: SimOS Multitasking Scheduler & Syscalls Verified!",
            required_harts: 1,
            max_cycles: 250_000,
        },
        LabSpec {
            id: "lab5_virtio_blk",
            number: 5,
            title: "Lab 5: VirtIO-MMIO v2 块设备驱动与描述符链 DMA",
            category: "存储子系统 / VirtIO",
            description: "完成 VirtIO-MMIO v2 状态机握手与 Split Virtqueue 配置，组织三段式描述符链对第 0 扇区执行 DMA 写入与读回校验。",
            path: "labs/lab5_virtio_blk/kernel.S",
            source: include_str!("../../../labs/lab5_virtio_blk/kernel.S"),
            expected_uart: "[PASS] Lab5: VirtIO-MMIO Block Sector R/W Checksum Verified!",
            required_harts: 1,
            max_cycles: 150_000,
        },
        LabSpec {
            id: "lab6_smp_spinlock",
            number: 6,
            title: "Lab 6: 双核 SMP 协同唤醒与 RV64A 原子自旋锁同步",
            category: "多核并发 / SMP 同步",
            description: "Hart 0 通过 SimSBI HSM 唤醒从核 Hart 1，双核并发竞争 amoswap.w.aq/rl 自旋锁与 amoadd.d 原子计数器各累加 100 次，验证精确和 200。",
            path: "labs/lab6_smp_spinlock/kernel.S",
            source: include_str!("../../../labs/lab6_smp_spinlock/kernel.S"),
            expected_uart: "[PASS] Lab6: SMP Dual-Hart Atomic Spinlock Counter = 200 Verified!",
            required_harts: 2,
            max_cycles: 200_000,
        },
        LabSpec {
            id: "lab7_branch_locality",
            number: 7,
            title: "Lab 7: 分支预测准确率与 L1-D 缓存局部性微架构剖析",
            category: "计算机体系结构 / 性能剖析",
            description: "对比单调规律分支与 16 位 Galois LFSR 伪随机分支，以及步长 8B 顺序遍历与步长 64B 跨缓存行遍历的 IPC、分支预测率与缓存命中率。",
            path: "labs/lab7_branch_locality/kernel.S",
            source: include_str!("../../../labs/lab7_branch_locality/kernel.S"),
            expected_uart: "[PASS] Lab7: Branch & Cache Locality Workload Completed!",
            required_harts: 1,
            max_cycles: 200_000,
        },
        LabSpec {
            id: "lab9_rva23_sstc",
            number: 9,
            title: "Lab 9: RVA23 位操作/条件选择扩展与 Sstc 零陷入定时器",
            category: "现代 ISA 扩展 / RVA23 & Sstc",
            description: "验证 RVA23 Zba(sh2add/sh3add/add.uw)、Zbb(rev8/orc.b/cpop/clz) 与 Zicond(czero.eqz/czero.nez)，并在开启 menvcfg.STCE 后由 S 态直写 stimecmp 处理 3 次时钟中断（零 M 态陷入）。",
            path: "labs/lab9_rva23_sstc/kernel.S",
            source: include_str!("../../../labs/lab9_rva23_sstc/kernel.S"),
            expected_uart: "[PASS] Lab9: RVA23 Zba/Zbb/Zicond & Sstc Zero-Trap Timer Verified!",
            required_harts: 1,
            max_cycles: 120_000,
        },
        LabSpec {
            id: "lab10_cow_demand_paging",
            number: 10,
            title: "Lab 10: Sv39 按需调页与写时复制 (CoW) 缺页异常恢复",
            category: "操作系统内核 / 高级虚存管理",
            description: "U 态访问未映射堆页触发 LoadPageFault(13) 动态分配匿名零页，写共享只读 CoW 页触发 StorePageFault(15) 分配拷贝 4KiB 私有帧并验证父页完好无损。",
            path: "labs/lab10_cow_demand_paging/kernel.S",
            source: include_str!("../../../labs/lab10_cow_demand_paging/kernel.S"),
            expected_uart: "[PASS] Lab10: Sv39 Demand Paging & Copy-on-Write Page Fault Recovery Verified!",
            required_harts: 1,
            max_cycles: 180_000,
        },
        LabSpec {
            id: "lab11_sv48_virtio_rng",
            number: 11,
            title: "Lab 11: Sv48 四级页表虚存、Zbs 位图页框分配与 VirtIO-RNG 熵源",
            category: "服务器级虚存架构 / Sv48 & Zbs & RNG",
            description: "基于 Zbs 单比特指令实现物理页框位图分配器，构建四级 Sv48 页表 (SATP MODE=9) 跳转至 48 位高半核虚址 0xFFFF800080000000，并读取 VirtIO-RNG 硬件熵源生成 KASLR 种子。",
            path: "labs/lab11_sv48_virtio_rng/kernel.S",
            source: include_str!("../../../labs/lab11_sv48_virtio_rng/kernel.S"),
            expected_uart: "[PASS] Lab11: Sv48 4-Level Paging, Zbs Bitmap & VirtIO-RNG Entropy Verified!",
            required_harts: 1,
            max_cycles: 150_000,
        },
    ]
}

/// 按实验 ID（如 `"lab1_hello_uart"`、`"lab10_cow_demand_paging"` 或简写 `"lab1"` / `"lab10"`）查找内置汇编教学实验。
pub fn find_builtin_lab(id_or_prefix: &str) -> Option<LabSpec> {
    let q = id_or_prefix.trim();
    let labs = builtin_asm_labs();
    if let Some(exact) = labs.iter().find(|l| l.id == q) {
        return Some(exact.clone());
    }
    let prefix_with_sep = format!("{q}_");
    labs.into_iter()
        .find(|l| l.id.starts_with(&prefix_with_sep) && q.starts_with("lab"))
}
