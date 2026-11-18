//! RISC-V Platform-Level Interrupt Controller (`plic.rs`).
//!
//! Mapped at [`PLIC_BASE`](crate::PLIC_BASE) (`0x0C00_0000`, size `0x0040_0000`).
//! Supports external interrupt sources `1..=31`, per-source priorities, pending bitmask,
//! and up to `16` target contexts (`2 * MAX_HARTS`: Context `2*h` = Hart `h` M-mode,
//! Context `2*h + 1` = Hart `h` S-mode) with enable masks (`+0x2000 + 0x80 * ctx`),
//! priority thresholds (`+0x20_0000 + 0x1000 * ctx`), and atomic Claim/Complete
//! (`+0x20_0004 + 0x1000 * ctx`) per the RISC-V PLIC 1.0.0 specification.

use crate::clint::MAX_HARTS;

/// Total number of PLIC target contexts (`2` contexts M/S per hart × `8` harts = `16`).
pub const PLIC_MAX_CONTEXTS: usize = MAX_HARTS * 2;

/// Base offset of IRQ source priority registers (`+0x0000`, `4 * irq` for `irq` in `1..=31`).
pub const PLIC_PRIORITY_OFFSET: u64 = 0x0000;
/// Offset of IRQ pending bitmask word (`+0x1000`, bits `1..=31`).
pub const PLIC_PENDING_OFFSET: u64 = 0x1000;
/// Offset of Context 0 (Hart 0 M-mode) enable bitmask (`+0x2000`).
pub const PLIC_MENABLE_OFFSET: u64 = 0x2000;
/// Offset of Context 1 (Hart 0 S-mode) enable bitmask (`+0x2080`).
pub const PLIC_SENABLE_OFFSET: u64 = 0x2080;
/// Stride between consecutive context enable bitmasks (`0x80`).
pub const PLIC_ENABLE_STRIDE: u64 = 0x0080;
/// Offset of Context 0 (Hart 0 M-mode) priority threshold (`+0x20_0000`).
pub const PLIC_MTHRESHOLD_OFFSET: u64 = 0x20_0000;
/// Offset of Context 0 (Hart 0 M-mode) claim/complete register (`+0x20_0004`).
pub const PLIC_MCLAIM_OFFSET: u64 = 0x20_0004;
/// Offset of Context 1 (Hart 0 S-mode) priority threshold (`+0x20_1000`).
pub const PLIC_STHRESHOLD_OFFSET: u64 = 0x20_1000;
/// Offset of Context 1 (Hart 0 S-mode) claim/complete register (`+0x20_1004`).
pub const PLIC_SCLAIM_OFFSET: u64 = 0x20_1004;
/// Stride between consecutive context threshold/claim blocks (`0x1000`).
pub const PLIC_CONTEXT_STRIDE: u64 = 0x1000;

/// Maximum IRQ ID supported (`1..=31`).
pub const PLIC_MAX_IRQ: u32 = 31;

/// RISC-V Platform-Level Interrupt Controller supporting 1..8 SMP harts (contexts `0..16`).
#[derive(Debug, Clone)]
pub struct Plic {
    priorities: [u32; 32],
    pending: u32,
    level_mask: u32,
    claimed: u32,
    enable: [u32; PLIC_MAX_CONTEXTS],
    threshold: [u32; PLIC_MAX_CONTEXTS],
}

impl Default for Plic {
    fn default() -> Self {
        Self::new()
    }
}

impl Plic {
    /// Creates a reset PLIC with all priorities, enables, thresholds, and pending bits cleared.
    pub fn new() -> Self {
        Self {
            priorities: [0; 32],
            pending: 0,
            level_mask: 0,
            claimed: 0,
            enable: [0; PLIC_MAX_CONTEXTS],
            threshold: [0; PLIC_MAX_CONTEXTS],
        }
    }

    /// Resets PLIC state to power-on defaults.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Updates the external interrupt wire level for source `irq` (`1..=31`).
    pub fn update_source(&mut self, irq: u32, level: bool) {
        if irq == 0 || irq > PLIC_MAX_IRQ {
            return;
        }
        let bit = 1u32 << irq;
        if level {
            self.level_mask |= bit;
            if (self.claimed & bit) == 0 {
                self.pending |= bit;
            }
        } else {
            self.level_mask &= !bit;
            self.pending &= !bit;
        }
    }

    /// Selects the highest-priority pending & enabled IRQ exceeding `threshold[ctx]` (`0` if none).
    ///
    /// Ties are broken in favor of the lowest IRQ ID (`1` beats `10`), per the RISC-V PLIC spec.
    pub fn best_pending_irq(&self, ctx: usize) -> u32 {
        if ctx >= PLIC_MAX_CONTEXTS {
            return 0;
        }
        let candidates = self.pending & self.enable[ctx];
        if candidates == 0 {
            return 0;
        }
        let thresh = self.threshold[ctx];
        let mut best_irq = 0u32;
        let mut best_prio = 0u32;
        for irq in 1..=PLIC_MAX_IRQ {
            if (candidates & (1u32 << irq)) != 0 {
                let prio = self.priorities[irq as usize];
                if prio > thresh && prio > best_prio {
                    best_prio = prio;
                    best_irq = irq;
                }
            }
        }
        best_irq
    }

    /// Returns `true` if Context 0 (Hart 0 M-mode, `MEIP`) has a deliverable external interrupt.
    #[inline]
    pub fn m_external_pending(&self) -> bool {
        self.best_pending_irq(0) != 0
    }

    /// Returns `true` if Context 1 (Hart 0 S-mode, `SEIP`) has a deliverable external interrupt.
    #[inline]
    pub fn s_external_pending(&self) -> bool {
        self.best_pending_irq(1) != 0
    }

    /// Returns `true` if `hart`'s M-mode context (`2 * hart`) has a deliverable external interrupt.
    #[inline]
    pub fn m_external_pending_for(&self, hart: usize) -> bool {
        self.best_pending_irq(hart.saturating_mul(2)) != 0
    }

    /// Returns `true` if `hart`'s S-mode context (`2 * hart + 1`) has a deliverable external interrupt.
    #[inline]
    pub fn s_external_pending_for(&self, hart: usize) -> bool {
        self.best_pending_irq(hart.saturating_mul(2).saturating_add(1)) != 0
    }

    /// Returns the raw pending bitmask (`+0x1000`).
    #[inline]
    pub fn pending_bits(&self) -> u32 {
        self.pending
    }

    /// Performs an atomic PLIC Claim for `ctx` (`2 * hart` = M-mode, `2 * hart + 1` = S-mode).
    pub fn claim(&mut self, ctx: usize) -> u32 {
        let irq = self.best_pending_irq(ctx);
        if irq != 0 {
            let bit = 1u32 << irq;
            self.pending &= !bit;
            self.claimed |= bit;
        }
        irq
    }

    /// Completes an in-service interrupt `irq` for `ctx`, re-opening its PLIC gateway.
    pub fn complete(&mut self, ctx: usize, irq: u32) {
        if ctx >= PLIC_MAX_CONTEXTS || irq == 0 || irq > PLIC_MAX_IRQ {
            return;
        }
        let bit = 1u32 << irq;
        if (self.enable[ctx] & bit) != 0 || (self.claimed & bit) != 0 {
            self.claimed &= !bit;
            if (self.level_mask & bit) != 0 {
                self.pending |= bit;
            }
        }
    }

    #[inline]
    fn decode_enable_ctx(offset: u64) -> Option<usize> {
        if offset >= PLIC_MENABLE_OFFSET {
            let rel = offset - PLIC_MENABLE_OFFSET;
            if rel % PLIC_ENABLE_STRIDE == 0 {
                let ctx = (rel / PLIC_ENABLE_STRIDE) as usize;
                if ctx < PLIC_MAX_CONTEXTS {
                    return Some(ctx);
                }
            }
        }
        None
    }

    #[inline]
    fn decode_context_reg(offset: u64) -> Option<(usize, u64)> {
        if offset >= PLIC_MTHRESHOLD_OFFSET {
            let rel = offset - PLIC_MTHRESHOLD_OFFSET;
            let ctx = (rel / PLIC_CONTEXT_STRIDE) as usize;
            let reg_off = rel % PLIC_CONTEXT_STRIDE;
            if ctx < PLIC_MAX_CONTEXTS {
                return Some((ctx, reg_off));
            }
        }
        None
    }

    /// Side-effect-free 32-bit register inspection (does not mutate `pending`/`claimed` on claim offsets).
    pub fn peek_u32(&self, offset: u64) -> u32 {
        match offset {
            0x0000 => 0,
            0x0004..=0x007c if offset % 4 == 0 => {
                let irq = (offset / 4) as usize;
                self.priorities[irq]
            }
            PLIC_PENDING_OFFSET => self.pending,
            _ => {
                if let Some(ctx) = Self::decode_enable_ctx(offset) {
                    return self.enable[ctx];
                }
                if let Some((ctx, reg_off)) = Self::decode_context_reg(offset) {
                    return match reg_off {
                        0x0000 => self.threshold[ctx],
                        0x0004 => self.best_pending_irq(ctx),
                        _ => 0,
                    };
                }
                0
            }
        }
    }

    /// Reads a 32-bit aligned PLIC MMIO register at `offset`.
    pub fn read_u32(&mut self, offset: u64) -> u32 {
        if let Some((ctx, 0x0004)) = Self::decode_context_reg(offset) {
            return self.claim(ctx);
        }
        self.peek_u32(offset)
    }

    /// Writes a 32-bit aligned PLIC MMIO register at `offset`.
    pub fn write_u32(&mut self, offset: u64, val: u32) {
        match offset {
            0x0000 => {} // IRQ 0 does not exist; priority is hardwired to 0.
            0x0004..=0x007c if offset % 4 == 0 => {
                let irq = (offset / 4) as usize;
                self.priorities[irq] = val;
            }
            _ => {
                if let Some(ctx) = Self::decode_enable_ctx(offset) {
                    self.enable[ctx] = val & !1u32;
                    return;
                }
                if let Some((ctx, reg_off)) = Self::decode_context_reg(offset) {
                    match reg_off {
                        0x0000 => self.threshold[ctx] = val,
                        0x0004 => self.complete(ctx, val),
                        _ => {}
                    }
                }
            }
        }
    }
}
