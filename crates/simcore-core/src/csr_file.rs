//! Privileged Control and Status Register File (`csr_file.rs`).
//!
//! Implements full RV64 Machine & Supervisor CSR state, shared `mstatus`/`sstatus` and
//! `mie`/`sie` + `mip`/`sip` views, WARL field sanitization, counter access control, and
//! live hardware interrupt line (`IrqState`) composition.

use simcore_hw::{IrqState, PmpUnit};
use simcore_isa::{
    csr_name, Exception, PrivMode, CSR_CYCLE, CSR_INSTRET, CSR_MARCHID, CSR_MCAUSE,
    CSR_MCOUNTEREN, CSR_MCYCLE, CSR_MEDELEG, CSR_MENVCFG, CSR_MEPC, CSR_MHARTID, CSR_MIDELEG,
    CSR_MIE, CSR_MIMPID, CSR_MINSTRET, CSR_MIP, CSR_MISA, CSR_MSCRATCH, CSR_MSTATUS, CSR_MTVAL,
    CSR_MTVEC, CSR_MVENDORID, CSR_PMPADDR0, CSR_PMPCFG0, CSR_PMPCFG2, CSR_SATP, CSR_SCAUSE,
    CSR_SCOUNTEREN, CSR_SENVCFG, CSR_SEPC, CSR_SIE, CSR_SIP, CSR_SSCRATCH, CSR_SSTATUS,
    CSR_STIMECMP, CSR_STVAL, CSR_STVEC, CSR_TIME, MIE_MEIE, MIE_MSIE, MIE_MTIE, MIE_SEIE,
    MIE_SSIE, MIE_STIE, SATP_MODE_BARE, SATP_MODE_SHIFT, SATP_MODE_SV39, SATP_MODE_SV48,
    STATUS_MIE, STATUS_MPIE, STATUS_MPP_MASK, STATUS_MPP_SHIFT, STATUS_MPRV, STATUS_MXR,
    STATUS_SIE, STATUS_SPIE, STATUS_SPP, STATUS_SUM, STATUS_SXL_64, STATUS_TSR, STATUS_TVM,
    STATUS_TW, STATUS_UXL_64,
};

/// Architectural `misa` encoding for `RV64IMACSU` (`MXL = 2` in bits `63:62`).
pub const MISA_RV64IMACSU: u64 = (2u64 << 62)
    | (1 << 0)  // A: Atomic extension
    | (1 << 2)  // C: Compressed extension
    | (1 << 8)  // I: RV64I base ISA
    | (1 << 12) // M: Integer Multiply/Divide
    | (1 << 18) // S: Supervisor mode implemented
    | (1 << 20); // U: User mode implemented

/// SimCore architectural implementation identifier (`"SIMC"` in ASCII).
pub const SIMCORE_MARCHID: u64 = 0x5349_4D43;
/// SimCore implementation version (`1`).
pub const SIMCORE_MIMPID: u64 = 1;

/// Floating-point status bits `FS[1:0]` (`mstatus[14:13]`) kept WARL-writable for C/OS compatibility.
pub const STATUS_FS_MASK: u64 = 0b11 << 13;
/// Summary dirty bit (`mstatus[63]`) asserted whenever `FS == 0b11`.
pub const STATUS_SD_BIT: u64 = 1u64 << 63;

/// Fixed RV64 `UXL = 2` and `SXL = 2` bits in `mstatus`.
pub const MSTATUS_XLEN_FIXED: u64 = STATUS_UXL_64 | STATUS_SXL_64;

/// Writable bitmask in `mstatus` (excluding `SD`, `UXL`, `SXL`).
pub const MSTATUS_WRITABLE_MASK: u64 = STATUS_SIE
    | STATUS_MIE
    | STATUS_SPIE
    | STATUS_MPIE
    | STATUS_SPP
    | STATUS_MPP_MASK
    | STATUS_FS_MASK
    | STATUS_MPRV
    | STATUS_SUM
    | STATUS_MXR
    | STATUS_TVM
    | STATUS_TW
    | STATUS_TSR;

/// Bits writable through the `sstatus` Supervisor view of `mstatus`.
pub const SSTATUS_WRITABLE_MASK: u64 =
    STATUS_SIE | STATUS_SPIE | STATUS_SPP | STATUS_FS_MASK | STATUS_SUM | STATUS_MXR;

/// Bits visible when reading `sstatus`.
pub const SSTATUS_READ_MASK: u64 = SSTATUS_WRITABLE_MASK | STATUS_UXL_64 | STATUS_SD_BIT;

/// Supervisor-level interrupt bitmask (`SSIE/SSIP`, `STIE/STIP`, `SEIE/SEIP`).
pub const S_INT_MASK: u64 = MIE_SSIE | MIE_STIE | MIE_SEIE;

/// Machine + Supervisor standard interrupt bitmask (`SS, MS, ST, MT, SE, ME`).
pub const ALL_INT_MASK: u64 = MIE_SSIE | MIE_MSIE | MIE_STIE | MIE_MTIE | MIE_SEIE | MIE_MEIE;

/// Default `medeleg` value programmed when booting directly into S-mode via `SimSBI`
/// (delegates U-ecall, breakpoints, misaligned/access/page faults while keeping S/M-ecall in M-mode).
pub const DEFAULT_SMODE_MEDELEG: u64 = 0x0000_b1ff;

/// Default `mideleg` value programmed when booting directly into S-mode via `SimSBI`.
pub const DEFAULT_SMODE_MIDELEG: u64 = S_INT_MASK;

/// `menvcfg` Bit 63: Supervisor Timer Counter Enable (`STCE`, `Sstc` extension).
pub const MENVCFG_STCE: u64 = 1u64 << 63;

/// Complete per-hart RV64 Privileged CSR bank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsrFile {
    /// Machine Status (`0x300`), backing `sstatus` (`0x100`).
    pub mstatus: u64,
    /// Machine ISA (`0x301`).
    pub misa: u64,
    /// Machine Exception Delegation (`0x302`).
    pub medeleg: u64,
    /// Machine Interrupt Delegation (`0x303`).
    pub mideleg: u64,
    /// Machine Interrupt Enable (`0x304`), backing `sie` (`0x104`).
    pub mie: u64,
    /// Machine Trap-Vector Base-Address (`0x305`).
    pub mtvec: u64,
    /// Machine Counter-Enable (`0x306`).
    pub mcounteren: u64,
    /// Machine Environment Configuration (`0x30A`).
    pub menvcfg: u64,
    /// Machine Scratch (`0x340`).
    pub mscratch: u64,
    /// Machine Exception PC (`0x341`).
    pub mepc: u64,
    /// Machine Trap Cause (`0x342`).
    pub mcause: u64,
    /// Machine Trap Value (`0x343`).
    pub mtval: u64,
    /// Software-writable pending interrupt bits (`SSIP`, `STIP`, `SEIP`) backing `mip`/`sip`.
    pub mip_sw: u64,

    /// Supervisor Trap-Vector Base-Address (`0x105`).
    pub stvec: u64,
    /// Supervisor Counter-Enable (`0x106`).
    pub scounteren: u64,
    /// Supervisor Environment Configuration (`0x10A`).
    pub senvcfg: u64,
    /// Supervisor Scratch (`0x140`).
    pub sscratch: u64,
    /// Supervisor Exception PC (`0x141`).
    pub sepc: u64,
    /// Supervisor Trap Cause (`0x142`).
    pub scause: u64,
    /// Supervisor Trap Value (`0x143`).
    pub stval: u64,
    /// Supervisor Address Translation and Protection (`0x180`).
    pub satp: u64,
    /// Supervisor Timer Compare (`0x14D`, Sstc / SimSBI timer compare threshold).
    pub stimecmp: u64,
    /// Indicates whether SimSBI `set_timer` armed a timer compare for this hart.
    pub sbi_timer_armed: bool,

    /// Physical Memory Protection Config 0 (`0x3A0`).
    pub pmpcfg0: u64,
    /// Physical Memory Protection Config 2 (`0x3A2`).
    pub pmpcfg2: u64,
    /// Physical Memory Protection Addresses `0..16` (`0x3B0..=0x3BF`).
    pub pmpaddr: [u64; 16],
    /// Fast cached flag indicating whether any PMP entry is active (`PmpUnit::is_any_enabled`).
    pub pmp_active: bool,

    /// Per-hart Machine Cycle Counter (`0xB00` / `0xC00`).
    pub mcycle: u64,
    /// Per-hart Machine Instructions-Retired Counter (`0xB02` / `0xC02`).
    pub minstret: u64,
    /// Hardware Thread ID (`0xF14`).
    pub mhartid: u64,
}

impl CsrFile {
    /// Creates a reset CSR bank for `hart_id` configured for `boot_mode`.
    pub fn new(hart_id: usize, boot_mode: PrivMode, enable_sbi: bool) -> Self {
        let (medeleg, mideleg) = if boot_mode == PrivMode::Supervisor && enable_sbi {
            (DEFAULT_SMODE_MEDELEG, DEFAULT_SMODE_MIDELEG)
        } else {
            (0, 0)
        };

        Self {
            mstatus: MSTATUS_XLEN_FIXED,
            misa: MISA_RV64IMACSU,
            medeleg,
            mideleg,
            mie: 0,
            mtvec: 0,
            mcounteren: 0x7,
            menvcfg: MENVCFG_STCE,
            mscratch: 0,
            mepc: 0,
            mcause: 0,
            mtval: 0,
            mip_sw: 0,
            stvec: 0,
            scounteren: 0x7,
            senvcfg: 0,
            sscratch: 0,
            sepc: 0,
            scause: 0,
            stval: 0,
            satp: 0,
            stimecmp: u64::MAX,
            sbi_timer_armed: false,
            pmpcfg0: 0,
            pmpcfg2: 0,
            pmpaddr: [0; 16],
            pmp_active: false,
            mcycle: 0,
            minstret: 0,
            mhartid: hart_id as u64,
        }
    }

    /// Resets all CSRs to power-on state for `boot_mode`.
    pub fn reset(&mut self, boot_mode: PrivMode, enable_sbi: bool) {
        *self = Self::new(self.mhartid as usize, boot_mode, enable_sbi);
    }

    /// Sanitizes raw `mstatus` writes per RV64 WARL rules (`UXL=2`, `SXL=2`, valid `MPP`, `SD` summary).
    #[inline]
    pub fn sanitize_mstatus(raw: u64) -> u64 {
        let mut val = (raw & MSTATUS_WRITABLE_MASK) | MSTATUS_XLEN_FIXED;
        let mpp = (val & STATUS_MPP_MASK) >> STATUS_MPP_SHIFT;
        if mpp == 0b10 {
            // 0b10 (Hypervisor) is reserved when H-extension is absent; WARL legalizes to User (0b00).
            val &= !STATUS_MPP_MASK;
        }
        if (val & STATUS_FS_MASK) == STATUS_FS_MASK {
            val |= STATUS_SD_BIT;
        }
        val
    }

    /// Returns the Supervisor `sstatus` view of `mstatus`.
    #[inline]
    pub const fn read_sstatus(&self) -> u64 {
        self.mstatus & SSTATUS_READ_MASK
    }

    /// Updates `mstatus` through the Supervisor `sstatus` writable mask.
    #[inline]
    pub fn write_sstatus(&mut self, val: u64) {
        let merged = (self.mstatus & !SSTATUS_WRITABLE_MASK) | (val & SSTATUS_WRITABLE_MASK);
        self.mstatus = Self::sanitize_mstatus(merged);
    }

    /// Arms or updates the SimSBI / S-mode timer compare threshold, clearing software `STIP`.
    #[inline]
    pub fn arm_sbi_timer(&mut self, stime_value: u64) {
        self.stimecmp = stime_value;
        self.sbi_timer_armed = true;
        self.mip_sw &= !MIE_STIE;
    }

    /// Sets or clears software `SSIP` (used by SimSBI IPI delivery).
    #[inline]
    pub fn set_ssip_pending(&mut self, pending: bool) {
        if pending {
            self.mip_sw |= MIE_SSIE;
        } else {
            self.mip_sw &= !MIE_SSIE;
        }
    }

    /// Clears `sstatus.SIE` (e.g. upon SBI HSM `hart_start` entry).
    #[inline]
    pub fn clear_sie(&mut self) {
        self.mstatus &= !STATUS_SIE;
    }

    /// Computes the live `mip` register value by combining software-writable `mip_sw` bits
    /// (`SSIP`, `STIP`, `SEIP`) with live hardware `IrqState` lines from `CLINT` and `PLIC`.
    #[inline]
    pub fn effective_mip(&self, hw_irq: IrqState, clint_mtime: u64, enable_sbi: bool) -> u64 {
        let mut mip = self.mip_sw & S_INT_MASK;
        if hw_irq.msip {
            mip |= MIE_MSIE;
        }
        if hw_irq.mtip {
            mip |= MIE_MTIE;
        }
        if hw_irq.meip {
            mip |= MIE_MEIE;
        }
        if hw_irq.seip {
            mip |= MIE_SEIE;
        }
        if (((self.menvcfg & MENVCFG_STCE) != 0 || self.sbi_timer_armed)
            && clint_mtime >= self.stimecmp)
            || (enable_sbi
                && !self.sbi_timer_armed
                && self.stimecmp == u64::MAX
                && self.mtvec == 0
                && (self.mie & MIE_MTIE) == 0
                && hw_irq.mtip)
        {
            mip |= MIE_STIE;
        }
        mip
    }

    /// Checks CSR privilege level, read-only rules, counter-enable, `Sstc`, and `TVM` traps.
    fn check_access(
        &self,
        csr: u16,
        priv_mode: PrivMode,
        is_write: bool,
        raw_instr: u32,
    ) -> Result<(), Exception> {
        if csr > 0x0FFF {
            return Err(Exception::IllegalInstruction(raw_instr));
        }
        let min_priv_bits = ((csr >> 8) & 0x3) as u8;
        // Hypervisor (0b10) CSRs are not implemented.
        if min_priv_bits == 0b10 || priv_mode.as_u8() < min_priv_bits {
            return Err(Exception::IllegalInstruction(raw_instr));
        }
        let is_read_only = ((csr >> 10) & 0x3) == 0b11;
        if is_write && is_read_only {
            return Err(Exception::IllegalInstruction(raw_instr));
        }

        // TVM check: S-mode access to `satp` faults when `mstatus.TVM == 1`.
        if csr == CSR_SATP && priv_mode == PrivMode::Supervisor && (self.mstatus & STATUS_TVM) != 0
        {
            return Err(Exception::IllegalInstruction(raw_instr));
        }

        // Sstc check: S-mode access to `stimecmp` requires `menvcfg.STCE == 1` and `mcounteren.TM == 1`.
        if csr == CSR_STIMECMP
            && priv_mode == PrivMode::Supervisor
            && ((self.menvcfg & MENVCFG_STCE) == 0 || (self.mcounteren & 0b10) == 0)
        {
            return Err(Exception::IllegalInstruction(raw_instr));
        }

        // Counter-enable checks for `cycle` (bit 0), `time` (bit 1), `instret` (bit 2).
        if matches!(csr, CSR_CYCLE | CSR_TIME | CSR_INSTRET) {
            let bit = 1u64 << (csr - CSR_CYCLE);
            if priv_mode < PrivMode::Machine && (self.mcounteren & bit) == 0 {
                return Err(Exception::IllegalInstruction(raw_instr));
            }
            if priv_mode == PrivMode::User && (self.scounteren & bit) == 0 {
                return Err(Exception::IllegalInstruction(raw_instr));
            }
        }

        Ok(())
    }

    /// Reads a CSR without privilege checks (for non-intrusive debuggers, Web Studio & snapshots).
    pub fn peek(&self, csr: u16, hw_irq: IrqState, clint_mtime: u64, enable_sbi: bool) -> Option<u64> {
        let val = match csr {
            CSR_SSTATUS => self.read_sstatus(),
            CSR_SIE => self.mie & S_INT_MASK,
            CSR_STVEC => self.stvec,
            CSR_SCOUNTEREN => self.scounteren,
            CSR_SENVCFG => self.senvcfg,
            CSR_SSCRATCH => self.sscratch,
            CSR_SEPC => self.sepc,
            CSR_SCAUSE => self.scause,
            CSR_STVAL => self.stval,
            CSR_SIP => self.effective_mip(hw_irq, clint_mtime, enable_sbi) & S_INT_MASK,
            CSR_STIMECMP => self.stimecmp,
            CSR_SATP => self.satp,

            CSR_MSTATUS => self.mstatus,
            CSR_MISA => self.misa,
            CSR_MEDELEG => self.medeleg,
            CSR_MIDELEG => self.mideleg,
            CSR_MIE => self.mie,
            CSR_MTVEC => self.mtvec,
            CSR_MCOUNTEREN => self.mcounteren,
            CSR_MENVCFG => self.menvcfg,
            CSR_MSCRATCH => self.mscratch,
            CSR_MEPC => self.mepc,
            CSR_MCAUSE => self.mcause,
            CSR_MTVAL => self.mtval,
            CSR_MIP => self.effective_mip(hw_irq, clint_mtime, enable_sbi),

            CSR_PMPCFG0 => self.pmpcfg0,
            CSR_PMPCFG2 => self.pmpcfg2,
            addr if (CSR_PMPADDR0..CSR_PMPADDR0 + 16).contains(&addr) => {
                self.pmpaddr[(addr - CSR_PMPADDR0) as usize]
            }

            CSR_MCYCLE | CSR_CYCLE => self.mcycle,
            CSR_TIME => clint_mtime,
            CSR_MINSTRET | CSR_INSTRET => self.minstret,

            CSR_MVENDORID => 0,
            CSR_MARCHID => SIMCORE_MARCHID,
            CSR_MIMPID => SIMCORE_MIMPID,
            CSR_MHARTID => self.mhartid,
            _ => return None,
        };
        Some(val)
    }

    /// Reads a CSR under architectural privilege & counter-enable checks.
    #[allow(clippy::too_many_arguments)]
    pub fn read_checked(
        &self,
        csr: u16,
        priv_mode: PrivMode,
        is_also_writing: bool,
        raw_instr: u32,
        hw_irq: IrqState,
        clint_mtime: u64,
        enable_sbi: bool,
    ) -> Result<u64, Exception> {
        self.check_access(csr, priv_mode, is_also_writing, raw_instr)?;
        self.peek(csr, hw_irq, clint_mtime, enable_sbi)
            .ok_or(Exception::IllegalInstruction(raw_instr))
    }

    /// Writes `val` to `csr` under architectural WARL rules (caller must run `read_checked` first).
    /// Returns `true` if `satp` was modified so the caller can refresh any cached fetch state.
    pub fn write_unchecked(&mut self, csr: u16, val: u64, clint_mtime: u64) -> bool {
        let mut satp_changed = false;
        match csr {
            CSR_SSTATUS => self.write_sstatus(val),
            CSR_SIE => {
                self.mie = (self.mie & !S_INT_MASK) | (val & S_INT_MASK);
            }
            CSR_STVEC => {
                // Mode 0 (Direct) or 1 (Vectored); 2 and 3 are reserved -> clear bit 1.
                self.stvec = val & !0b10;
            }
            CSR_SCOUNTEREN => self.scounteren = val & 0xFFFF_FFFF,
            CSR_SENVCFG => self.senvcfg = val,
            CSR_SSCRATCH => self.sscratch = val,
            CSR_SEPC => self.sepc = val & !1,
            CSR_SCAUSE => self.scause = val,
            CSR_STVAL => self.stval = val,
            CSR_SIP => {
                // Only SSIP (bit 1) is writable via `sip`.
                self.mip_sw = (self.mip_sw & !MIE_SSIE) | (val & MIE_SSIE);
            }
            CSR_STIMECMP => {
                self.stimecmp = val;
                self.sbi_timer_armed = true;
                if val > clint_mtime {
                    self.mip_sw &= !MIE_STIE;
                }
            }
            CSR_SATP => {
                let mode = val >> SATP_MODE_SHIFT;
                if (mode == SATP_MODE_BARE || mode == SATP_MODE_SV39 || mode == SATP_MODE_SV48)
                    && self.satp != val
                {
                    self.satp = val;
                    satp_changed = true;
                }
            }

            CSR_MSTATUS => {
                self.mstatus = Self::sanitize_mstatus(val);
            }
            CSR_MISA => {
                // WARL fixed RV64IMACSU
            }
            CSR_MEDELEG => {
                // EnvCallFromM (bit 11) is never delegatable per RISC-V spec.
                self.medeleg = val & !(1u64 << 11);
            }
            CSR_MIDELEG => {
                self.mideleg = val & S_INT_MASK;
            }
            CSR_MIE => {
                self.mie = val & ALL_INT_MASK;
            }
            CSR_MTVEC => {
                self.mtvec = val & !0b10;
            }
            CSR_MCOUNTEREN => self.mcounteren = val & 0xFFFF_FFFF,
            CSR_MENVCFG => self.menvcfg = val,
            CSR_MSCRATCH => self.mscratch = val,
            CSR_MEPC => self.mepc = val & !1,
            CSR_MCAUSE => self.mcause = val,
            CSR_MTVAL => self.mtval = val,
            CSR_MIP => {
                let writable_mask = if (self.menvcfg & MENVCFG_STCE) != 0 {
                    S_INT_MASK & !MIE_STIE
                } else {
                    S_INT_MASK
                };
                self.mip_sw = val & writable_mask;
                if (self.menvcfg & MENVCFG_STCE) == 0
                    && (val & MIE_STIE) == 0
                    && self.stimecmp <= clint_mtime
                {
                    self.stimecmp = u64::MAX;
                    self.sbi_timer_armed = false;
                }
            }

            CSR_PMPCFG0 => {
                let mut unit = PmpUnit {
                    pmpcfg0: self.pmpcfg0,
                    pmpcfg2: self.pmpcfg2,
                    pmpaddr: self.pmpaddr,
                };
                unit.write_pmpcfg0(val);
                self.pmpcfg0 = unit.pmpcfg0;
                self.pmp_active = PmpUnit::is_any_enabled(self.pmpcfg0, self.pmpcfg2);
                satp_changed = true;
            }
            CSR_PMPCFG2 => {
                let mut unit = PmpUnit {
                    pmpcfg0: self.pmpcfg0,
                    pmpcfg2: self.pmpcfg2,
                    pmpaddr: self.pmpaddr,
                };
                unit.write_pmpcfg2(val);
                self.pmpcfg2 = unit.pmpcfg2;
                self.pmp_active = PmpUnit::is_any_enabled(self.pmpcfg0, self.pmpcfg2);
                satp_changed = true;
            }
            addr if (CSR_PMPADDR0..CSR_PMPADDR0 + 16).contains(&addr) => {
                let mut unit = PmpUnit {
                    pmpcfg0: self.pmpcfg0,
                    pmpcfg2: self.pmpcfg2,
                    pmpaddr: self.pmpaddr,
                };
                unit.write_pmpaddr((addr - CSR_PMPADDR0) as usize, val);
                self.pmpaddr = unit.pmpaddr;
                satp_changed = true;
            }

            CSR_MCYCLE => self.mcycle = val,
            CSR_MINSTRET => self.minstret = val,
            _ => {}
        }
        satp_changed
    }

    /// Exports key named CSRs `(name, addr, value)` for UI telemetry & CLI inspection.
    pub fn dump_named(
        &self,
        hw_irq: IrqState,
        clint_mtime: u64,
        enable_sbi: bool,
    ) -> Vec<(&'static str, u16, u64)> {
        const DISPLAY_CSRS: &[u16] = &[
            CSR_MSTATUS,
            CSR_SSTATUS,
            CSR_MTVEC,
            CSR_STVEC,
            CSR_MEPC,
            CSR_SEPC,
            CSR_MCAUSE,
            CSR_SCAUSE,
            CSR_MTVAL,
            CSR_STVAL,
            CSR_SATP,
            CSR_MIE,
            CSR_MIP,
            CSR_SIE,
            CSR_SIP,
            CSR_MEDELEG,
            CSR_MIDELEG,
            CSR_MSCRATCH,
            CSR_SSCRATCH,
            CSR_MISA,
            CSR_MHARTID,
        ];
        let mut out = Vec::with_capacity(DISPLAY_CSRS.len());
        for &addr in DISPLAY_CSRS {
            if let (Some(name), Some(val)) = (
                csr_name(addr),
                self.peek(addr, hw_irq, clint_mtime, enable_sbi),
            ) {
                out.push((name, addr, val));
            }
        }
        out
    }

    /// Exports raw architectural `(csr_addr, value)` pairs for `simcore-trace` `HartSnapshot`.
    pub fn export_sparse_blob(&self) -> Vec<(u16, u64)> {
        let mut v = vec![
            (CSR_MSTATUS, self.mstatus),
            (CSR_MEDELEG, self.medeleg),
            (CSR_MIDELEG, self.mideleg),
            (CSR_MIE, self.mie),
            (CSR_MTVEC, self.mtvec),
            (CSR_MCOUNTEREN, self.mcounteren),
            (CSR_MENVCFG, self.menvcfg),
            (CSR_MSCRATCH, self.mscratch),
            (CSR_MEPC, self.mepc),
            (CSR_MCAUSE, self.mcause),
            (CSR_MTVAL, self.mtval),
            (CSR_MIP, self.mip_sw),
            (CSR_STVEC, self.stvec),
            (CSR_SCOUNTEREN, self.scounteren),
            (CSR_SENVCFG, self.senvcfg),
            (CSR_SSCRATCH, self.sscratch),
            (CSR_SEPC, self.sepc),
            (CSR_SCAUSE, self.scause),
            (CSR_STVAL, self.stval),
            (CSR_SATP, self.satp),
            (CSR_STIMECMP, self.stimecmp),
            (CSR_MCYCLE, self.mcycle),
            (CSR_MINSTRET, self.minstret),
        ];
        for (i, &addr_val) in self.pmpaddr.iter().enumerate() {
            if addr_val != 0 {
                v.push((CSR_PMPADDR0 + i as u16, addr_val));
            }
        }
        if self.pmpcfg0 != 0 {
            v.push((CSR_PMPCFG0, self.pmpcfg0));
        }
        if self.pmpcfg2 != 0 {
            v.push((CSR_PMPCFG2, self.pmpcfg2));
        }
        v
    }

    /// Restores CSR values from a `(csr_addr, value)` slice (including locked or omitted PMP CSRs).
    pub fn restore_sparse_blob(&mut self, blob: &[(u16, u64)]) {
        self.pmpcfg0 = 0;
        self.pmpcfg2 = 0;
        self.pmpaddr = [0; 16];
        for &(csr, val) in blob {
            match csr {
                CSR_MIP => self.mip_sw = val & S_INT_MASK,
                CSR_STIMECMP => {
                    self.stimecmp = val;
                    self.sbi_timer_armed = val != u64::MAX;
                }
                CSR_PMPCFG0 => {
                    self.pmpcfg0 = val & 0x9F9F_9F9F_9F9F_9F9F;
                }
                CSR_PMPCFG2 => {
                    self.pmpcfg2 = val & 0x9F9F_9F9F_9F9F_9F9F;
                }
                addr if (CSR_PMPADDR0..CSR_PMPADDR0 + 16).contains(&addr) => {
                    self.pmpaddr[(addr - CSR_PMPADDR0) as usize] = val;
                }
                _ => {
                    let _ = self.write_unchecked(csr, val, 0);
                }
            }
        }
        self.pmp_active = PmpUnit::is_any_enabled(self.pmpcfg0, self.pmpcfg2);
    }
}
