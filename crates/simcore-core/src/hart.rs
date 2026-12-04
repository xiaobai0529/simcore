//! SMP Hardware Thread (`HartState`) & Trap/Interrupt Delivery (`hart.rs`).
//!
//! Models 1..=8 symmetric multiprocessing (SMP) RISC-V 64-bit hardware threads (`HartState`),
//! including `x0..x31` general-purpose registers (`x0` hardwired to `0`), privilege levels
//! (`M`/`S`/`U`), `WFI` sleep/wake semantics, `HSM` start/stop lifecycle, `LR/SC` atomic
//! reservation tracking, per-privilege cycle accounting, and Direct/Vectored trap entry/return.

use crate::csr_file::{CsrFile, DEFAULT_SMODE_MEDELEG, DEFAULT_SMODE_MIDELEG};
use simcore_hw::IrqState;
use simcore_isa::{
    Exception, Interrupt, PrivMode, Trap, MIE_MEIE, MIE_MSIE, MIE_MTIE, MIE_SEIE, MIE_SSIE,
    MIE_STIE, STATUS_MIE, STATUS_MPIE, STATUS_MPP_MASK, STATUS_MPP_SHIFT, STATUS_MPRV, STATUS_SIE,
    STATUS_SPIE, STATUS_SPP, STATUS_TSR,
};

/// Intra-block decode cache cursor allowing sequential instructions within a pre-decoded
/// basic block on the same 4 KiB physical page to bypass instruction re-decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockCursor {
    /// Direct-mapped slot index in [`DecodeCache`](crate::decode_cache::DecodeCache).
    pub slot: usize,
    /// Starting physical address of the cached block (`DecodedBlock::start_paddr`), verifying
    /// that another SMP hart has not evicted/replaced `slot` with a colliding block.
    pub block_start_paddr: u64,
    /// Expected virtual `pc` for the next sequential instruction.
    pub expected_pc: u64,
    /// Physical address corresponding to `expected_pc`.
    pub current_paddr: u64,
    /// Next instruction index (`1..len`) within the cached block.
    pub instr_idx: u8,
    /// Global fetch epoch when the block was entered.
    pub global_epoch: u64,
    /// Physical page epoch when the block was entered.
    pub page_epoch: u64,
}

/// QEMU SoftTLB / Spike-style single-entry micro-TLB (`uITLB` / `uDTLB`) caching a validated
/// 4 KiB virtual-to-physical page translation after hardware permissions and `PTE_A` (plus `PTE_D`
/// for stores) have already been verified and committed in physical DRAM.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SoftTlbEntry {
    /// Whether this micro-TLB entry holds an active validated translation.
    pub valid: bool,
    /// Cached `satp` value (`MODE`, `ASID`, `PPN`).
    pub satp: u64,
    /// Effective privilege encoding (`0=U`, `1=S`, `3=M`) validated for this entry.
    pub eff_priv: u8,
    /// Relevant `mstatus` permission bits (`STATUS_SUM | STATUS_MXR`) at validation time.
    pub status_perm_bits: u64,
    /// Canonical virtual 4 KiB page base (`vaddr & !0xFFF`).
    pub vpage: u64,
    /// Translated physical 4 KiB page base (`paddr & !0xFFF`).
    pub ppage: u64,
    /// `true` if the entire 4 KiB physical page `[ppage .. ppage + 4096)` resides within `DRAM`.
    pub is_ram: bool,
    /// Global `DecodeCache` `fetch_epoch` when this entry was populated (`O(1)` shootdown).
    pub epoch: u64,
    /// Hardware `TlbProfiler` generation verifying residency in the 32-entry profiler TLB.
    pub tlb_gen: u64,
}

/// Architectural & microarchitectural state of a single RISC-V 64-bit SMP Hart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HartState {
    /// Hardware Thread ID (`0..MAX_HARTS`, exposed via `mhartid`).
    pub hart_id: usize,
    /// Current 64-bit Program Counter (`PC`).
    pub pc: u64,
    /// Current architectural privilege mode (`User = 0`, `Supervisor = 1`, `Machine = 3`).
    pub priv_mode: PrivMode,
    /// 32 64-bit General-Purpose Registers (`x0` is hardwired to `0`).
    pub gpr: [u64; 32],
    /// Privileged Control and Status Register bank.
    pub csrs: CsrFile,
    /// `true` when suspended at a `wfi` instruction waiting for a locally enabled interrupt.
    pub wfi: bool,
    /// `true` when the hart is actively running (`STARTED` in SBI HSM; Hart 0 starts `true`,
    /// secondary harts `1..N` start `false` unless `start_all_harts` is enabled).
    pub started: bool,
    /// Active `lr.w`/`lr.d` physical address reservation (`None` when cleared).
    pub lr_reservation: Option<u64>,
    /// Per-privilege-level cycle counters indexed by `priv_mode as usize` (`[U=0, S=1, 2=0, M=3]`).
    pub priv_cycles: [u64; 4],
    /// Ephemeral intra-block decode cache cursor (cleared on branches, jumps, CSR writes, and traps).
    pub block_cursor: Option<BlockCursor>,
    /// Fast-path Instruction micro-TLB (`uITLB`).
    pub uitlb: SoftTlbEntry,
    /// Fast-path Data Read micro-TLB (`uDTLB` Load/LR).
    pub udtlb_r: SoftTlbEntry,
    /// Fast-path Data Write micro-TLB (`uDTLB` Store/SC/AMO, populated only after `PTE_D == 1`).
    pub udtlb_w: SoftTlbEntry,
}

impl HartState {
    /// Creates a new `HartState` at `reset_pc`.
    pub fn new(
        hart_id: usize,
        reset_pc: u64,
        boot_mode: PrivMode,
        started: bool,
        enable_sbi: bool,
    ) -> Self {
        Self {
            hart_id,
            pc: reset_pc,
            priv_mode: boot_mode,
            gpr: [0; 32],
            csrs: CsrFile::new(hart_id, boot_mode, enable_sbi),
            wfi: false,
            started,
            lr_reservation: None,
            priv_cycles: [0; 4],
            block_cursor: None,
            uitlb: SoftTlbEntry::default(),
            udtlb_r: SoftTlbEntry::default(),
            udtlb_w: SoftTlbEntry::default(),
        }
    }

    /// Flushes transient `uITLB`, `uDTLB`, and `BlockCursor` fast-path caches on this hart.
    #[inline]
    pub fn flush_soft_tlb(&mut self) {
        self.block_cursor = None;
        self.uitlb.valid = false;
        self.udtlb_r.valid = false;
        self.udtlb_w.valid = false;
    }

    /// Resets this hart to power-on state at `reset_pc`.
    pub fn reset(&mut self, reset_pc: u64, boot_mode: PrivMode, started: bool, enable_sbi: bool) {
        *self = Self::new(self.hart_id, reset_pc, boot_mode, started, enable_sbi);
    }

    /// Reads general-purpose register `idx` (`x0` always returns `0`).
    #[inline(always)]
    pub const fn read_gpr(&self, idx: u8) -> u64 {
        if idx == 0 {
            0
        } else {
            self.gpr[(idx as usize) & 31]
        }
    }

    /// Writes `val` to general-purpose register `idx` (writes to `x0` are discarded).
    #[inline(always)]
    pub fn write_gpr(&mut self, idx: u8, val: u64) {
        let r = (idx as usize) & 31;
        if r != 0 {
            self.gpr[r] = val;
        }
    }

    /// Configures and starts this hart via SimSBI HSM `sbi_hart_start`.
    pub fn start_hsm(&mut self, start_addr: u64, opaque: u64) {
        self.pc = start_addr & !1;
        self.priv_mode = PrivMode::Supervisor;
        if self.csrs.medeleg == 0 {
            self.csrs.medeleg = DEFAULT_SMODE_MEDELEG;
        }
        if self.csrs.mideleg == 0 {
            self.csrs.mideleg = DEFAULT_SMODE_MIDELEG;
        }
        self.csrs.satp = 0;
        self.csrs.mie = 0;
        self.csrs.mip_sw = 0;
        self.csrs.stimecmp = u64::MAX;
        self.csrs.sbi_timer_armed = false;
        self.csrs.stvec = 0;
        self.csrs.sscratch = 0;
        self.csrs.sepc = 0;
        self.csrs.scause = 0;
        self.csrs.stval = 0;
        self.csrs.clear_sie();
        self.gpr = [0; 32];
        self.gpr[10] = self.hart_id as u64;
        self.gpr[11] = opaque;
        self.wfi = false;
        self.started = true;
        self.lr_reservation = None;
        self.flush_soft_tlb();
    }

    /// Returns cumulative cycles spent in User mode (`U`).
    #[inline]
    pub const fn u_cycles(&self) -> u64 {
        self.priv_cycles[PrivMode::User as usize]
    }

    /// Returns cumulative cycles spent in Supervisor mode (`S`).
    #[inline]
    pub const fn s_cycles(&self) -> u64 {
        self.priv_cycles[PrivMode::Supervisor as usize]
    }

    /// Returns cumulative cycles spent in Machine mode (`M`).
    #[inline]
    pub const fn m_cycles(&self) -> u64 {
        self.priv_cycles[PrivMode::Machine as usize]
    }

    /// Records one elapsed clock cycle in the hart's current privilege mode and `mcycle`.
    #[inline]
    pub fn record_cycle(&mut self) {
        self.priv_cycles[self.priv_mode as usize] =
            self.priv_cycles[self.priv_mode as usize].wrapping_add(1);
        self.csrs.mcycle = self.csrs.mcycle.wrapping_add(1);
    }

    /// Evaluates pending & enabled interrupts according to RISC-V Privileged Spec Section 3.1.9.
    ///
    /// Also wakes `self.wfi` whenever `(effective_mip & mie) != 0` even if global `MIE`/`SIE` is `0`.
    pub fn check_pending_interrupt(
        &mut self,
        hw_irq: IrqState,
        clint_mtime: u64,
        enable_sbi: bool,
    ) -> Option<Interrupt> {
        let mip = self.csrs.effective_mip(hw_irq, clint_mtime, enable_sbi);
        let pending = mip & self.csrs.mie;
        if pending == 0 {
            return None;
        }

        // Per RISC-V Privileged Spec: WFI resumes execution whenever any locally enabled interrupt
        // (`mip & mie != 0`) becomes pending, independent of global `MIE`/`SIE` or `mideleg`.
        self.wfi = false;

        let mideleg = self.csrs.mideleg;
        let m_pending = pending & !mideleg;
        let s_pending = pending & mideleg;

        let m_enabled = self.priv_mode < PrivMode::Machine
            || (self.priv_mode == PrivMode::Machine && (self.csrs.mstatus & STATUS_MIE) != 0);
        if m_enabled && m_pending != 0 {
            return Self::highest_priority_interrupt(m_pending);
        }

        let s_enabled = self.priv_mode < PrivMode::Supervisor
            || (self.priv_mode == PrivMode::Supervisor && (self.csrs.mstatus & STATUS_SIE) != 0);
        if s_enabled && s_pending != 0 {
            return Self::highest_priority_interrupt(s_pending);
        }

        None
    }

    /// Selects the highest-priority pending interrupt bit per RISC-V architectural priority:
    /// `MEI (11) > MSI (3) > MTI (7) > SEI (9) > SSI (1) > STI (5)`.
    #[inline]
    fn highest_priority_interrupt(mask: u64) -> Option<Interrupt> {
        if (mask & MIE_MEIE) != 0 {
            Some(Interrupt::MachineExternal)
        } else if (mask & MIE_MSIE) != 0 {
            Some(Interrupt::MachineSoftware)
        } else if (mask & MIE_MTIE) != 0 {
            Some(Interrupt::MachineTimer)
        } else if (mask & MIE_SEIE) != 0 {
            Some(Interrupt::SupervisorExternal)
        } else if (mask & MIE_SSIE) != 0 {
            Some(Interrupt::SupervisorSoftware)
        } else if (mask & MIE_STIE) != 0 {
            Some(Interrupt::SupervisorTimer)
        } else {
            None
        }
    }

    /// Computes which privilege mode (`Machine` or `Supervisor`) handles `trap` from `self.priv_mode`.
    #[inline]
    pub fn trap_target_priv(&self, trap: Trap) -> PrivMode {
        if self.priv_mode == PrivMode::Machine {
            return PrivMode::Machine;
        }
        let delegated = match trap {
            Trap::Interrupt(intr) => (self.csrs.mideleg & (1u64 << intr.code())) != 0,
            Trap::Exception(exc) => {
                let code = exc.cause_code();
                code < 64 && (self.csrs.medeleg & (1u64 << code)) != 0
            }
        };
        if delegated {
            PrivMode::Supervisor
        } else {
            PrivMode::Machine
        }
    }

    /// Returns the trap vector base register (`stvec` or `mtvec`) for `target_priv`.
    #[inline]
    pub const fn tvec_for(&self, target_priv: PrivMode) -> u64 {
        match target_priv {
            PrivMode::Supervisor => self.csrs.stvec,
            _ => self.csrs.mtvec,
        }
    }

    /// Architectural trap entry: updates `xepc`, `xcause`, `xtval`, `mstatus`, `priv_mode`, and `pc`,
    /// supporting both Direct (`mode == 0`) and Vectored (`mode == 1`) trap-vector modes.
    ///
    /// Returns the `target_priv` entered (`Machine` or `Supervisor`).
    pub fn take_trap(&mut self, trap: Trap, epc: u64, tval: u64) -> PrivMode {
        let target_priv = self.trap_target_priv(trap);
        let cause = trap.cause_code();
        self.wfi = false;
        self.lr_reservation = None;
        self.flush_soft_tlb();

        match target_priv {
            PrivMode::Supervisor => {
                self.csrs.sepc = epc & !1;
                self.csrs.scause = cause;
                self.csrs.stval = tval;

                let mut s = self.csrs.mstatus;
                let sie_was_set = (s & STATUS_SIE) != 0;
                if sie_was_set {
                    s |= STATUS_SPIE;
                } else {
                    s &= !STATUS_SPIE;
                }
                s &= !STATUS_SIE;
                if self.priv_mode == PrivMode::Supervisor {
                    s |= STATUS_SPP;
                } else {
                    s &= !STATUS_SPP;
                }
                self.csrs.mstatus = CsrFile::sanitize_mstatus(s);

                let base = self.csrs.stvec & !0b11;
                let mode = self.csrs.stvec & 0b11;
                self.pc = match (mode, trap) {
                    (1, Trap::Interrupt(intr)) => base.wrapping_add(4 * intr.code()),
                    _ => base,
                };
                self.priv_mode = PrivMode::Supervisor;
            }
            _ => {
                self.csrs.mepc = epc & !1;
                self.csrs.mcause = cause;
                self.csrs.mtval = tval;

                let mut s = self.csrs.mstatus;
                let mie_was_set = (s & STATUS_MIE) != 0;
                if mie_was_set {
                    s |= STATUS_MPIE;
                } else {
                    s &= !STATUS_MPIE;
                }
                s &= !STATUS_MIE;
                s = (s & !STATUS_MPP_MASK) | ((self.priv_mode.as_u8() as u64) << STATUS_MPP_SHIFT);
                self.csrs.mstatus = CsrFile::sanitize_mstatus(s);

                let base = self.csrs.mtvec & !0b11;
                let mode = self.csrs.mtvec & 0b11;
                self.pc = match (mode, trap) {
                    (1, Trap::Interrupt(intr)) => base.wrapping_add(4 * intr.code()),
                    _ => base,
                };
                self.priv_mode = PrivMode::Machine;
            }
        }

        target_priv
    }

    /// Executes `mret` (Machine-mode trap return), returning the restored `pc`.
    pub fn exec_mret(&mut self, raw_instr: u32) -> Result<u64, Exception> {
        if self.priv_mode != PrivMode::Machine {
            return Err(Exception::IllegalInstruction(raw_instr));
        }

        let mut s = self.csrs.mstatus;
        let mpp_raw = ((s & STATUS_MPP_MASK) >> STATUS_MPP_SHIFT) as u8;
        let next_priv = PrivMode::from_u8(mpp_raw).unwrap_or(PrivMode::User);
        let mpie = (s & STATUS_MPIE) != 0;

        if mpie {
            s |= STATUS_MIE;
        } else {
            s &= !STATUS_MIE;
        }
        s |= STATUS_MPIE;
        // MPP is set to least-privileged supported mode (User = 0).
        s &= !STATUS_MPP_MASK;
        if next_priv != PrivMode::Machine {
            s &= !STATUS_MPRV;
        }
        self.csrs.mstatus = CsrFile::sanitize_mstatus(s);

        self.priv_mode = next_priv;
        self.lr_reservation = None;
        self.flush_soft_tlb();
        Ok(self.csrs.mepc & !1)
    }

    /// Executes `sret` (Supervisor-mode trap return), returning the restored `pc`.
    pub fn exec_sret(&mut self, raw_instr: u32) -> Result<u64, Exception> {
        if self.priv_mode < PrivMode::Supervisor {
            return Err(Exception::IllegalInstruction(raw_instr));
        }
        if self.priv_mode == PrivMode::Supervisor && (self.csrs.mstatus & STATUS_TSR) != 0 {
            return Err(Exception::IllegalInstruction(raw_instr));
        }

        let mut s = self.csrs.mstatus;
        let spp = (s & STATUS_SPP) != 0;
        let next_priv = if spp {
            PrivMode::Supervisor
        } else {
            PrivMode::User
        };
        let spie = (s & STATUS_SPIE) != 0;

        if spie {
            s |= STATUS_SIE;
        } else {
            s &= !STATUS_SIE;
        }
        s |= STATUS_SPIE;
        s &= !STATUS_SPP;
        s &= !STATUS_MPRV;
        self.csrs.mstatus = CsrFile::sanitize_mstatus(s);

        self.priv_mode = next_priv;
        self.lr_reservation = None;
        self.flush_soft_tlb();
        Ok(self.csrs.sepc & !1)
    }
}
