//! 控制与状态寄存器（CSR）地址、位掩码与符号映射模块 / Control and Status Registers Metadata
//!
//! 定义 RV64 特权架构（Machine / Supervisor / Unprivileged Counters / PMP）的标准 12-bit CSR 地址常量、
//! `mstatus`/`sstatus`/`mie`/`mip`/`satp` 关键状态位掩码，以及 CSR 名称与地址的双向解析函数。

// ============================================================================
// Supervisor-Level CSRs (0x100 - 0x1FF)
// ============================================================================

/// Supervisor Status Register (`sstatus`)
pub const CSR_SSTATUS: u16 = 0x100;
/// Supervisor Interrupt-Enable Register (`sie`)
pub const CSR_SIE: u16 = 0x104;
/// Supervisor Trap Handler Base Address (`stvec`)
pub const CSR_STVEC: u16 = 0x105;
/// Supervisor Counter Enable (`scounteren`)
pub const CSR_SCOUNTEREN: u16 = 0x106;
/// Supervisor Environment Configuration (`senvcfg`)
pub const CSR_SENVCFG: u16 = 0x10A;
/// Scratch Register for Supervisor Trap Handlers (`sscratch`)
pub const CSR_SSCRATCH: u16 = 0x140;
/// Supervisor Exception Program Counter (`sepc`)
pub const CSR_SEPC: u16 = 0x141;
/// Supervisor Trap Cause (`scause`)
pub const CSR_SCAUSE: u16 = 0x142;
/// Supervisor Bad Address or Instruction (`stval`)
pub const CSR_STVAL: u16 = 0x143;
/// Supervisor Interrupt Pending (`sip`)
pub const CSR_SIP: u16 = 0x144;
/// Supervisor Timer Compare (`stimecmp`, Sstc extension)
pub const CSR_STIMECMP: u16 = 0x14D;
/// Supervisor Address Translation and Protection (`satp`)
pub const CSR_SATP: u16 = 0x180;

// ============================================================================
// Machine-Level CSRs (0x300 - 0x3FF, 0xB00+, 0xF11+)
// ============================================================================

/// Machine Status Register (`mstatus`)
pub const CSR_MSTATUS: u16 = 0x300;
/// ISA and Extensions (`misa`)
pub const CSR_MISA: u16 = 0x301;
/// Machine Exception Delegation Register (`medeleg`)
pub const CSR_MEDELEG: u16 = 0x302;
/// Machine Interrupt Delegation Register (`mideleg`)
pub const CSR_MIDELEG: u16 = 0x303;
/// Machine Interrupt-Enable Register (`mie`)
pub const CSR_MIE: u16 = 0x304;
/// Machine Trap-Handler Base Address (`mtvec`)
pub const CSR_MTVEC: u16 = 0x305;
/// Machine Counter Enable (`mcounteren`)
pub const CSR_MCOUNTEREN: u16 = 0x306;
/// Machine Environment Configuration (`menvcfg`)
pub const CSR_MENVCFG: u16 = 0x30A;
/// Scratch Register for Machine Trap Handlers (`mscratch`)
pub const CSR_MSCRATCH: u16 = 0x340;
/// Machine Exception Program Counter (`mepc`)
pub const CSR_MEPC: u16 = 0x341;
/// Machine Trap Cause (`mcause`)
pub const CSR_MCAUSE: u16 = 0x342;
/// Machine Bad Address or Instruction (`mtval`)
pub const CSR_MTVAL: u16 = 0x343;
/// Machine Interrupt Pending (`mip`)
pub const CSR_MIP: u16 = 0x344;

/// Physical Memory Protection Configuration 0 (`pmpcfg0`)
pub const CSR_PMPCFG0: u16 = 0x3A0;
/// Physical Memory Protection Configuration 2 (`pmpcfg2`, RV64 entries 8..15)
pub const CSR_PMPCFG2: u16 = 0x3A2;
/// Physical Memory Protection Address 0 (`pmpaddr0`)
pub const CSR_PMPADDR0: u16 = 0x3B0;
/// Physical Memory Protection Address 1 (`pmpaddr1`)
pub const CSR_PMPADDR1: u16 = 0x3B1;
/// Physical Memory Protection Address 2 (`pmpaddr2`)
pub const CSR_PMPADDR2: u16 = 0x3B2;
/// Physical Memory Protection Address 3 (`pmpaddr3`)
pub const CSR_PMPADDR3: u16 = 0x3B3;
/// Physical Memory Protection Address 4 (`pmpaddr4`)
pub const CSR_PMPADDR4: u16 = 0x3B4;
/// Physical Memory Protection Address 5 (`pmpaddr5`)
pub const CSR_PMPADDR5: u16 = 0x3B5;
/// Physical Memory Protection Address 6 (`pmpaddr6`)
pub const CSR_PMPADDR6: u16 = 0x3B6;
/// Physical Memory Protection Address 7 (`pmpaddr7`)
pub const CSR_PMPADDR7: u16 = 0x3B7;
/// Physical Memory Protection Address 8 (`pmpaddr8`)
pub const CSR_PMPADDR8: u16 = 0x3B8;
/// Physical Memory Protection Address 9 (`pmpaddr9`)
pub const CSR_PMPADDR9: u16 = 0x3B9;
/// Physical Memory Protection Address 10 (`pmpaddr10`)
pub const CSR_PMPADDR10: u16 = 0x3BA;
/// Physical Memory Protection Address 11 (`pmpaddr11`)
pub const CSR_PMPADDR11: u16 = 0x3BB;
/// Physical Memory Protection Address 12 (`pmpaddr12`)
pub const CSR_PMPADDR12: u16 = 0x3BC;
/// Physical Memory Protection Address 13 (`pmpaddr13`)
pub const CSR_PMPADDR13: u16 = 0x3BD;
/// Physical Memory Protection Address 14 (`pmpaddr14`)
pub const CSR_PMPADDR14: u16 = 0x3BE;
/// Physical Memory Protection Address 15 (`pmpaddr15`)
pub const CSR_PMPADDR15: u16 = 0x3BF;

/// Machine Cycle Counter (`mcycle`)
pub const CSR_MCYCLE: u16 = 0xB00;
/// Machine Instructions-Retired Counter (`minstret`)
pub const CSR_MINSTRET: u16 = 0xB02;

// ============================================================================
// Unprivileged Read-Only Counters (0xC00 - 0xC02)
// ============================================================================

/// Cycle Counter for RDCYCLE instruction (`cycle`)
pub const CSR_CYCLE: u16 = 0xC00;
/// Timer for RDTIME instruction (`time`)
pub const CSR_TIME: u16 = 0xC01;
/// Instructions-Retired Counter for RDINSTRET instruction (`instret`)
pub const CSR_INSTRET: u16 = 0xC02;

// ============================================================================
// Machine Information Registers (0xF11 - 0xF14)
// ============================================================================

/// Vendor ID (`mvendorid`)
pub const CSR_MVENDORID: u16 = 0xF11;
/// Architecture ID (`marchid`)
pub const CSR_MARCHID: u16 = 0xF12;
/// Implementation ID (`mimpid`)
pub const CSR_MIMPID: u16 = 0xF13;
/// Hardware Thread ID (`mhartid`)
pub const CSR_MHARTID: u16 = 0xF14;

// ============================================================================
// Status & Interrupt Bit Masks (RV64 mstatus / sstatus / mie / mip)
// ============================================================================

/// `mstatus`/`sstatus` Bit 1: Supervisor Interrupt Enable (`SIE`)
pub const STATUS_SIE: u64 = 1 << 1;
/// `mstatus` Bit 3: Machine Interrupt Enable (`MIE`)
pub const STATUS_MIE: u64 = 1 << 3;
/// `mstatus`/`sstatus` Bit 5: Supervisor Previous Interrupt Enable (`SPIE`)
pub const STATUS_SPIE: u64 = 1 << 5;
/// `mstatus` Bit 7: Machine Previous Interrupt Enable (`MPIE`)
pub const STATUS_MPIE: u64 = 1 << 7;
/// `mstatus`/`sstatus` Bit 8: Supervisor Previous Privilege (`SPP`: 0=U, 1=S)
pub const STATUS_SPP: u64 = 1 << 8;
/// `mstatus` MPP 字段起始位偏移（Bits 12:11）
pub const STATUS_MPP_SHIFT: u32 = 11;
/// `mstatus` Bits 12:11: Machine Previous Privilege Mask (`MPP`)
pub const STATUS_MPP_MASK: u64 = 0b11 << 11;
/// `mstatus` Bit 17: Modify Privilege (`MPRV`)
pub const STATUS_MPRV: u64 = 1 << 17;
/// `mstatus`/`sstatus` Bit 18: Permit Supervisor User Memory access (`SUM`)
pub const STATUS_SUM: u64 = 1 << 18;
/// `mstatus`/`sstatus` Bit 19: Make eXecutable Readable (`MXR`)
pub const STATUS_MXR: u64 = 1 << 19;
/// `mstatus` Bit 20: Trap Virtual Memory (`TVM`)
pub const STATUS_TVM: u64 = 1 << 20;
/// `mstatus` Bit 21: Timeout Wait (`TW`)
pub const STATUS_TW: u64 = 1 << 21;
/// `mstatus` Bit 22: Trap SRET (`TSR`)
pub const STATUS_TSR: u64 = 1 << 22;
/// `mstatus`/`sstatus` Bits 33:32: U-mode XLEN = 64 (`UXL = 2`)
pub const STATUS_UXL_64: u64 = 2 << 32;
/// `mstatus` Bits 35:34: S-mode XLEN = 64 (`SXL = 2`)
pub const STATUS_SXL_64: u64 = 2 << 34;

/// `mie`/`mip`/`sie`/`sip` Bit 1: Supervisor Software Interrupt (`SSIE` / `SSIP`)
pub const MIE_SSIE: u64 = 1 << 1;
/// `mie`/`mip` Bit 3: Machine Software Interrupt (`MSIE` / `MSIP`)
pub const MIE_MSIE: u64 = 1 << 3;
/// `mie`/`mip`/`sie`/`sip` Bit 5: Supervisor Timer Interrupt (`STIE` / `STIP`)
pub const MIE_STIE: u64 = 1 << 5;
/// `mie`/`mip` Bit 7: Machine Timer Interrupt (`MTIE` / `MTIP`)
pub const MIE_MTIE: u64 = 1 << 7;
/// `mie`/`mip`/`sie`/`sip` Bit 9: Supervisor External Interrupt (`SEIE` / `SEIP`)
pub const MIE_SEIE: u64 = 1 << 9;
/// `mie`/`mip` Bit 11: Machine External Interrupt (`MEIE` / `MEIP`)
pub const MIE_MEIE: u64 = 1 << 11;

/// `satp` 寄存器 MODE 字段位移（Bits 63:60 in RV64）
pub const SATP_MODE_SHIFT: u32 = 60;
/// `satp` Bare 无分页模式（`MODE = 0`）
pub const SATP_MODE_BARE: u64 = 0;
/// `satp` Sv39 三级页表分页模式（`MODE = 8`）
pub const SATP_MODE_SV39: u64 = 8;
/// `satp` Sv48 四级页表分页模式（`MODE = 9`）
pub const SATP_MODE_SV48: u64 = 9;
/// `satp` PPN 物理页号掩码（Bits 43:0）
pub const SATP_PPN_MASK: u64 = (1u64 << 44) - 1;

const CSR_TABLE: &[(u16, &str)] = &[
    (CSR_SSTATUS, "sstatus"),
    (CSR_SIE, "sie"),
    (CSR_STVEC, "stvec"),
    (CSR_SCOUNTEREN, "scounteren"),
    (CSR_SENVCFG, "senvcfg"),
    (CSR_SSCRATCH, "sscratch"),
    (CSR_SEPC, "sepc"),
    (CSR_SCAUSE, "scause"),
    (CSR_STVAL, "stval"),
    (CSR_SIP, "sip"),
    (CSR_STIMECMP, "stimecmp"),
    (CSR_SATP, "satp"),
    (CSR_MSTATUS, "mstatus"),
    (CSR_MISA, "misa"),
    (CSR_MEDELEG, "medeleg"),
    (CSR_MIDELEG, "mideleg"),
    (CSR_MIE, "mie"),
    (CSR_MTVEC, "mtvec"),
    (CSR_MCOUNTEREN, "mcounteren"),
    (CSR_MENVCFG, "menvcfg"),
    (CSR_MSCRATCH, "mscratch"),
    (CSR_MEPC, "mepc"),
    (CSR_MCAUSE, "mcause"),
    (CSR_MTVAL, "mtval"),
    (CSR_MIP, "mip"),
    (CSR_PMPCFG0, "pmpcfg0"),
    (CSR_PMPCFG2, "pmpcfg2"),
    (CSR_PMPADDR0, "pmpaddr0"),
    (CSR_PMPADDR1, "pmpaddr1"),
    (CSR_PMPADDR2, "pmpaddr2"),
    (CSR_PMPADDR3, "pmpaddr3"),
    (CSR_PMPADDR4, "pmpaddr4"),
    (CSR_PMPADDR5, "pmpaddr5"),
    (CSR_PMPADDR6, "pmpaddr6"),
    (CSR_PMPADDR7, "pmpaddr7"),
    (CSR_PMPADDR8, "pmpaddr8"),
    (CSR_PMPADDR9, "pmpaddr9"),
    (CSR_PMPADDR10, "pmpaddr10"),
    (CSR_PMPADDR11, "pmpaddr11"),
    (CSR_PMPADDR12, "pmpaddr12"),
    (CSR_PMPADDR13, "pmpaddr13"),
    (CSR_PMPADDR14, "pmpaddr14"),
    (CSR_PMPADDR15, "pmpaddr15"),
    (CSR_MCYCLE, "mcycle"),
    (CSR_MINSTRET, "minstret"),
    (CSR_CYCLE, "cycle"),
    (CSR_TIME, "time"),
    (CSR_INSTRET, "instret"),
    (CSR_MVENDORID, "mvendorid"),
    (CSR_MARCHID, "marchid"),
    (CSR_MIMPID, "mimpid"),
    (CSR_MHARTID, "mhartid"),
];

/// 查询 12 位 CSR 地址对应的标准架构名称。
///
/// 若为未知或自定义 CSR 地址，则返回 `None`。
pub fn csr_name(addr: u16) -> Option<&'static str> {
    for &(csr_addr, name) in CSR_TABLE {
        if csr_addr == addr {
            return Some(name);
        }
    }
    None
}

/// 将 CSR 符号名称（或 `0x000..=0xFFF` 十六进制字面量）解析为 12 位 CSR 地址。
///
/// 支持大小写不敏感的标准 CSR 名称（如 `"mstatus"`, `"satp"`, `"pmpaddr0"`）以及合法范围内的十六进制数值（如 `"0x300"`）。
pub fn parse_csr(name: &str) -> Option<u16> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }

    for &(addr, csr_str) in CSR_TABLE {
        if trimmed.eq_ignore_ascii_case(csr_str) {
            return Some(addr);
        }
    }

    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return u16::from_str_radix(hex, 16)
                .ok()
                .filter(|&val| val <= 0x0FFF);
        }
    }

    None
}
