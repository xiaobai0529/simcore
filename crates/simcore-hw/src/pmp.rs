//! RISC-V Privileged Physical Memory Protection (`pmp.rs`).
//!
//! Implements the architectural 16-entry RV64 Physical Memory Protection (`PMP`) unit
//! specified in Volume II of the RISC-V Instruction Set Manual (Section 3.7):
//! - Address matching modes: `OFF (0)`, `TOR (1)`, `NA4 (2)`, and `NAPOT (3)`
//! - Permission bits: `R (bit 0)`, `W (bit 1)`, `X (bit 2)`, and Lock `L (bit 7)`
//! - Static priority ordering `0..16` (lowest matching index wins)
//! - Boundary-straddling rejection (accesses partially overlapping a PMP region fault)
//! - Machine-mode (`priv_mode == 3`) default allow & unlocked entry bypass (`L == 0`),
//!   and S/U-mode (`priv_mode < 3`) default deny when no PMP entry matches.

use crate::BusAccessKind;

/// Number of architectural PMP entries (`pmpaddr0..pmpaddr15`).
pub const PMP_NUM_ENTRIES: usize = 16;

/// PMP configuration bit 0: Read permission (`R`).
pub const PMP_R: u8 = 0x01;
/// PMP configuration bit 1: Write permission (`W`).
pub const PMP_W: u8 = 0x02;
/// PMP configuration bit 2: Execute permission (`X`).
pub const PMP_X: u8 = 0x04;
/// PMP configuration bits `[4:3]`: Address-matching mode mask (`A`).
pub const PMP_A_MASK: u8 = 0x18;
/// PMP configuration bit 7: Lock / Machine-mode enforcement bit (`L`).
pub const PMP_L: u8 = 0x80;

/// Architectural privilege encoding for Machine mode (`M = 3`).
pub const PRIV_MACHINE: u8 = 3;

/// Address-matching mode (`A` field, bits `[4:3]`) of a PMP configuration byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PmpMode {
    /// `0`: Null region (disabled).
    Off = 0,
    /// `1`: Top of Range (`[pmpaddr[i-1] << 2, pmpaddr[i] << 2)`, or `[0, pmpaddr[0] << 2)` for `i = 0`).
    Tor = 1,
    /// `2`: Naturally aligned 4-byte region (`[pmpaddr[i] << 2, (pmpaddr[i] << 2) + 4)`).
    Na4 = 2,
    /// `3`: Naturally aligned power-of-two region (`>= 8` bytes, encoded via trailing ones).
    Napot = 3,
}

impl PmpMode {
    /// Extracts [`PmpMode`] from an 8-bit `pmp_i_cfg` byte.
    #[inline]
    pub const fn from_cfg(cfg: u8) -> Self {
        match (cfg >> 3) & 0x03 {
            1 => Self::Tor,
            2 => Self::Na4,
            3 => Self::Napot,
            _ => Self::Off,
        }
    }
}

/// Extracts the 8-bit `pmp_i_cfg` configuration byte for entry `idx` (`0..16`) from RV64 `(pmpcfg0, pmpcfg2)`.
#[inline]
pub const fn extract_pmp_cfg(pmpcfg0: u64, pmpcfg2: u64, idx: usize) -> u8 {
    if idx < 8 {
        ((pmpcfg0 >> (idx * 8)) & 0xFF) as u8
    } else if idx < 16 {
        ((pmpcfg2 >> ((idx - 8) * 8)) & 0xFF) as u8
    } else {
        0
    }
}

/// Decodes entry `idx` into `(mode, start_inclusive, end_exclusive)` in 128-bit byte addresses.
///
/// Returns `None` if `mode == PmpMode::Off` or if a `TOR` region has `start >= end` (empty range).
pub fn decode_pmp_range(
    idx: usize,
    cfg: u8,
    pmpaddr: &[u64; PMP_NUM_ENTRIES],
) -> Option<(PmpMode, u128, u128)> {
    if idx >= PMP_NUM_ENTRIES {
        return None;
    }
    let mode = PmpMode::from_cfg(cfg);
    match mode {
        PmpMode::Off => None,
        PmpMode::Tor => {
            let start = if idx == 0 {
                0u128
            } else {
                (pmpaddr[idx - 1] as u128) << 2
            };
            let end = (pmpaddr[idx] as u128) << 2;
            if start < end {
                Some((mode, start, end))
            } else {
                None
            }
        }
        PmpMode::Na4 => {
            let start = (pmpaddr[idx] as u128) << 2;
            Some((mode, start, start + 4))
        }
        PmpMode::Napot => {
            let addr = pmpaddr[idx];
            let trailing_ones = addr.trailing_ones();
            if trailing_ones == 64 {
                // All 64 bits of pmpaddr are 1 -> covers the entire physical address space.
                Some((mode, 0, u128::MAX))
            } else {
                let clear_bits = trailing_ones + 1;
                let addr_mask = if clear_bits >= 64 {
                    0u64
                } else {
                    !((1u64 << clear_bits) - 1)
                };
                let start = ((addr & addr_mask) as u128) << 2;
                let size = 1u128 << (trailing_ones + 3);
                Some((mode, start, start.saturating_add(size)))
            }
        }
    }
}

/// Evaluates RV64 Physical Memory Protection (`PMP`) permissions for a physical memory access.
///
/// # Arguments
/// - `pmpcfg0`: RV64 CSR `0x3A0` (`pmp0cfg..pmp7cfg`)
/// - `pmpcfg2`: RV64 CSR `0x3A2` (`pmp8cfg..pmp15cfg`)
/// - `pmpaddr`: 16-element array of RV64 CSRs `0x3B0..0x3BF` (`pmpaddr0..pmpaddr15`)
/// - `paddr`: starting physical byte address of the memory transaction
/// - `len`: access width in bytes (`1`, `2`, `4`, or `8`; `0` is treated as `1`)
/// - `priv_mode_u8`: privilege level (`0` = U, `1` = S, `3` = M)
/// - `kind`: [`BusAccessKind`] (`Fetch` checks `X`, `Load` checks `R`, `Store` checks `W`)
///
/// # Returns
/// `true` if the access is permitted by PMP, or `false` if an access fault must be raised.
pub fn check_pmp_access(
    pmpcfg0: u64,
    pmpcfg2: u64,
    pmpaddr: &[u64; PMP_NUM_ENTRIES],
    paddr: u64,
    len: u8,
    priv_mode_u8: u8,
    kind: BusAccessKind,
) -> bool {
    let width = (len.max(1)) as u128;
    let access_start = paddr as u128;
    let access_end = access_start.saturating_add(width);

    for idx in 0..PMP_NUM_ENTRIES {
        let cfg = extract_pmp_cfg(pmpcfg0, pmpcfg2, idx);
        let Some((_, region_start, region_end)) = decode_pmp_range(idx, cfg, pmpaddr) else {
            continue;
        };

        // Check if [access_start, access_end) overlaps [region_start, region_end)
        if access_end <= region_start || access_start >= region_end {
            continue;
        }

        let locked = (cfg & PMP_L) != 0;

        // Partial overlap (straddling a PMP region boundary):
        // Per RISC-V Privileged Spec 3.7.1, straddling accesses fail if S/U mode or if locked;
        // even in unlocked M-mode, if it doesn't fully fit, check remaining entries or deny if S/U/L.
        let fully_contained = access_start >= region_start && access_end <= region_end;
        if !fully_contained {
            if priv_mode_u8 != PRIV_MACHINE || locked {
                return false;
            }
            // Unlocked M-mode straddling an unlocked entry: verify whether any higher-indexed
            // locked entry overlaps and denies the access; otherwise M-mode succeeds.
            continue;
        }

        // Full match on highest-priority matching entry `idx`:
        // Machine mode bypasses permission bits unless `L == 1`.
        if priv_mode_u8 == PRIV_MACHINE && !locked {
            return true;
        }

        // Reserved R=0, W=1 encoding never grants access per RISC-V Privileged Spec.
        if (cfg & PMP_R) == 0 && (cfg & PMP_W) != 0 {
            return false;
        }

        return match kind {
            BusAccessKind::Fetch => (cfg & PMP_X) != 0,
            BusAccessKind::Load => (cfg & PMP_R) != 0,
            BusAccessKind::Store => (cfg & PMP_W) != 0,
        };
    }

    // No PMP entry matched: M-mode is permitted by default; S/U-mode is denied by default.
    priv_mode_u8 == PRIV_MACHINE
}

/// Stateful 16-entry RV64 PMP register file helper with architectural `L`-bit write locking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PmpUnit {
    /// Packed `pmp0cfg..pmp7cfg` register (`CSR_PMPCFG0 = 0x3A0`).
    pub pmpcfg0: u64,
    /// Packed `pmp8cfg..pmp15cfg` register (`CSR_PMPCFG2 = 0x3A2`).
    pub pmpcfg2: u64,
    /// Address registers `pmpaddr0..pmpaddr15` (`0x3B0..0x3BF`).
    pub pmpaddr: [u64; PMP_NUM_ENTRIES],
}

impl Default for PmpUnit {
    fn default() -> Self {
        Self::new()
    }
}

impl PmpUnit {
    /// Creates a reset `PmpUnit` with all entries set to `OFF` (`0`).
    pub const fn new() -> Self {
        Self {
            pmpcfg0: 0,
            pmpcfg2: 0,
            pmpaddr: [0; PMP_NUM_ENTRIES],
        }
    }

    /// Creates an OpenSBI-style permissive `PmpUnit` where entry 0 grants `R|W|X` NAPOT over all memory.
    pub const fn permissive() -> Self {
        let mut pmpaddr = [0; PMP_NUM_ENTRIES];
        pmpaddr[0] = u64::MAX;
        Self {
            pmpcfg0: (PMP_R | PMP_W | PMP_X | (3 << 3)) as u64, // 0x1F: NAPOT | X | W | R
            pmpcfg2: 0,
            pmpaddr,
        }
    }

    /// Returns `true` if at least one of the 16 PMP entries has a non-`OFF` matching mode.
    #[inline]
    pub fn is_any_enabled(pmpcfg0: u64, pmpcfg2: u64) -> bool {
        const A_MASK_ALL_BYTES: u64 = 0x1818_1818_1818_1818;
        ((pmpcfg0 | pmpcfg2) & A_MASK_ALL_BYTES) != 0
    }

    /// Resets all PMP registers (only hardware reset clears `L = 1` locked entries).
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Returns `true` if PMP entry `idx` has its Lock bit (`L`) set.
    #[inline]
    pub fn entry_locked(&self, idx: usize) -> bool {
        (extract_pmp_cfg(self.pmpcfg0, self.pmpcfg2, idx) & PMP_L) != 0
    }

    /// Writes `pmpcfg0` while honoring `L`-bit immutability on locked entries `0..8`.
    pub fn write_pmpcfg0(&mut self, val: u64) {
        let mut next = self.pmpcfg0;
        for i in 0..8 {
            if !self.entry_locked(i) {
                let shift = i * 8;
                let byte = ((val >> shift) & 0x9F) as u64; // bits 5..6 are WIRI (0)
                next = (next & !(0xFFu64 << shift)) | (byte << shift);
            }
        }
        self.pmpcfg0 = next;
    }

    /// Writes `pmpcfg2` while honoring `L`-bit immutability on locked entries `8..16`.
    pub fn write_pmpcfg2(&mut self, val: u64) {
        let mut next = self.pmpcfg2;
        for i in 8..16 {
            if !self.entry_locked(i) {
                let shift = (i - 8) * 8;
                let byte = ((val >> shift) & 0x9F) as u64;
                next = (next & !(0xFFu64 << shift)) | (byte << shift);
            }
        }
        self.pmpcfg2 = next;
    }

    /// Writes `pmpaddr[idx]` while honoring both `idx` lock and `idx + 1` locked-`TOR` immutability.
    pub fn write_pmpaddr(&mut self, idx: usize, val: u64) {
        if idx >= PMP_NUM_ENTRIES || self.entry_locked(idx) {
            return;
        }
        if idx + 1 < PMP_NUM_ENTRIES {
            let next_cfg = extract_pmp_cfg(self.pmpcfg0, self.pmpcfg2, idx + 1);
            if (next_cfg & PMP_L) != 0 && PmpMode::from_cfg(next_cfg) == PmpMode::Tor {
                return;
            }
        }
        self.pmpaddr[idx] = val;
    }

    /// Evaluates PMP permissions against this `PmpUnit`'s registers via [`check_pmp_access`].
    #[inline]
    pub fn check(&self, paddr: u64, len: u8, priv_mode_u8: u8, kind: BusAccessKind) -> bool {
        check_pmp_access(
            self.pmpcfg0,
            self.pmpcfg2,
            &self.pmpaddr,
            paddr,
            len,
            priv_mode_u8,
            kind,
        )
    }
}
