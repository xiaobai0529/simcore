//! RISC-V Core-Local Interrupter (`clint.rs`).
//!
//! Mapped at [`CLINT_BASE`](crate::CLINT_BASE) (`0x0200_0000`, size `0x10000`).
//! Provides machine-level software interrupts (`msip[hart]` at `+0x0000 + 4 * hart`) and
//! real-time timer interrupts (`mtimecmp[hart]` at `+0x4000 + 8 * hart`, shared `mtime` at `+0xbff8`)
//! for up to [`MAX_HARTS`] (`8`) SMP cores, with convenient Hart 0 methods for single-core callers.

/// Maximum number of SMP harts supported by CLINT and PLIC (`8`).
pub const MAX_HARTS: usize = 8;

/// Base offset of Machine Software Interrupt Pending registers (`msip[hart]` at `+0x0000 + 4 * hart`).
pub const CLINT_MSIP_OFFSET: u64 = 0x0000;
/// Base offset of Machine Timer Compare registers (`mtimecmp[hart]` at `+0x4000 + 8 * hart`).
pub const CLINT_MTIMECMP_OFFSET: u64 = 0x4000;
/// Offset of shared 64-bit Machine Time counter (`mtime` at `+0xbff8`).
pub const CLINT_MTIME_OFFSET: u64 = 0xbff8;

/// Core-Local Interrupter generating per-hart `MSIP` (software IPI) and `MTIP` (timer) interrupts.
#[derive(Debug, Clone)]
pub struct Clint {
    msip: [u32; MAX_HARTS],
    mtimecmp: [u64; MAX_HARTS],
    mtime: u64,
}

impl Default for Clint {
    fn default() -> Self {
        Self::new()
    }
}

impl Clint {
    /// Creates a reset CLINT with `msip = [0; 8]`, `mtime = 0`, and `mtimecmp = [u64::MAX; 8]`
    /// so timer interrupts remain disarmed until software configures `mtimecmp`.
    pub fn new() -> Self {
        Self {
            msip: [0; MAX_HARTS],
            mtimecmp: [u64::MAX; MAX_HARTS],
            mtime: 0,
        }
    }

    /// Resets CLINT registers to power-on state.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Advances shared `mtime` by `delta` cycles/ticks.
    #[inline]
    pub fn tick(&mut self, delta: u64) {
        self.mtime = self.mtime.wrapping_add(delta);
    }

    /// Returns the current 64-bit shared `mtime` counter value.
    #[inline]
    pub fn mtime(&self) -> u64 {
        self.mtime
    }

    /// Directly sets `mtime`.
    #[inline]
    pub fn set_mtime(&mut self, val: u64) {
        self.mtime = val;
    }

    /// Returns Hart 0's 64-bit `mtimecmp` compare threshold.
    #[inline]
    pub fn mtimecmp(&self) -> u64 {
        self.mtimecmp[0]
    }

    /// Returns `mtimecmp` for `hart` (`0..MAX_HARTS`).
    #[inline]
    pub fn mtimecmp_for(&self, hart: usize) -> u64 {
        self.mtimecmp.get(hart).copied().unwrap_or(u64::MAX)
    }

    /// Directly sets Hart 0's `mtimecmp`.
    #[inline]
    pub fn set_mtimecmp(&mut self, val: u64) {
        self.mtimecmp[0] = val;
    }

    /// Directly sets `mtimecmp` for `hart` (`0..MAX_HARTS`).
    #[inline]
    pub fn set_mtimecmp_for(&mut self, hart: usize, val: u64) {
        if let Some(slot) = self.mtimecmp.get_mut(hart) {
            *slot = val;
        }
    }

    /// Returns Hart 0's `msip` register (`0` or `1`).
    #[inline]
    pub fn msip(&self) -> u32 {
        self.msip[0] & 1
    }

    /// Returns `msip` (`0` or `1`) for `hart` (`0..MAX_HARTS`).
    #[inline]
    pub fn msip_for(&self, hart: usize) -> u32 {
        self.msip.get(hart).copied().unwrap_or(0) & 1
    }

    /// Directly sets Hart 0's `msip` (only bit 0 is architectural).
    #[inline]
    pub fn set_msip(&mut self, val: u32) {
        self.msip[0] = val & 1;
    }

    /// Directly sets `msip` for `hart` (`0..MAX_HARTS`).
    #[inline]
    pub fn set_msip_for(&mut self, hart: usize, val: u32) {
        if let Some(slot) = self.msip.get_mut(hart) {
            *slot = val & 1;
        }
    }

    /// Returns `true` when Hart 0's timer interrupt is pending (`mtime >= mtimecmp[0]`).
    #[inline]
    pub fn timer_irq_pending(&self) -> bool {
        self.mtime >= self.mtimecmp[0]
    }

    /// Returns `true` when `hart`'s timer interrupt is pending (`mtime >= mtimecmp[hart]`).
    #[inline]
    pub fn timer_irq_pending_for(&self, hart: usize) -> bool {
        self.mtime >= self.mtimecmp_for(hart)
    }

    /// Returns `true` when Hart 0's software interrupt is pending (`(msip[0] & 1) != 0`).
    #[inline]
    pub fn sw_irq_pending(&self) -> bool {
        (self.msip[0] & 1) != 0
    }

    /// Returns `true` when `hart`'s software interrupt (IPI) is pending (`(msip[hart] & 1) != 0`).
    #[inline]
    pub fn sw_irq_pending_for(&self, hart: usize) -> bool {
        self.msip_for(hart) != 0
    }

    /// Reads a single byte at `offset` within CLINT (`0..0x10000`), side-effect free.
    pub fn read_byte(&self, offset: u64) -> u8 {
        let msip_end = CLINT_MSIP_OFFSET + (MAX_HARTS as u64) * 4;
        let mtimecmp_end = CLINT_MTIMECMP_OFFSET + (MAX_HARTS as u64) * 8;
        if (CLINT_MSIP_OFFSET..msip_end).contains(&offset) {
            let rel = (offset - CLINT_MSIP_OFFSET) as usize;
            let hart = rel / 4;
            let byte_idx = rel % 4;
            self.msip[hart].to_le_bytes()[byte_idx]
        } else if (CLINT_MTIMECMP_OFFSET..mtimecmp_end).contains(&offset) {
            let rel = (offset - CLINT_MTIMECMP_OFFSET) as usize;
            let hart = rel / 8;
            let byte_idx = rel % 8;
            self.mtimecmp[hart].to_le_bytes()[byte_idx]
        } else if (CLINT_MTIME_OFFSET..CLINT_MTIME_OFFSET + 8).contains(&offset) {
            let idx = (offset - CLINT_MTIME_OFFSET) as usize;
            self.mtime.to_le_bytes()[idx]
        } else {
            0
        }
    }

    /// Writes a single byte at `offset` within CLINT (`0..0x10000`).
    pub fn write_byte(&mut self, offset: u64, val: u8) {
        let msip_end = CLINT_MSIP_OFFSET + (MAX_HARTS as u64) * 4;
        let mtimecmp_end = CLINT_MTIMECMP_OFFSET + (MAX_HARTS as u64) * 8;
        if (CLINT_MSIP_OFFSET..msip_end).contains(&offset) {
            let rel = (offset - CLINT_MSIP_OFFSET) as usize;
            let hart = rel / 4;
            let byte_idx = rel % 4;
            if byte_idx == 0 {
                self.msip[hart] = (val & 1) as u32;
            }
        } else if (CLINT_MTIMECMP_OFFSET..mtimecmp_end).contains(&offset) {
            let rel = (offset - CLINT_MTIMECMP_OFFSET) as usize;
            let hart = rel / 8;
            let byte_idx = rel % 8;
            let mut bytes = self.mtimecmp[hart].to_le_bytes();
            bytes[byte_idx] = val;
            self.mtimecmp[hart] = u64::from_le_bytes(bytes);
        } else if (CLINT_MTIME_OFFSET..CLINT_MTIME_OFFSET + 8).contains(&offset) {
            let idx = (offset - CLINT_MTIME_OFFSET) as usize;
            let mut bytes = self.mtime.to_le_bytes();
            bytes[idx] = val;
            self.mtime = u64::from_le_bytes(bytes);
        }
    }

    /// Reads a little-endian 16-bit value at `offset`.
    pub fn read_u16(&self, offset: u64) -> u16 {
        u16::from_le_bytes([self.read_byte(offset), self.read_byte(offset + 1)])
    }

    /// Reads a little-endian 32-bit value at `offset`.
    pub fn read_u32(&self, offset: u64) -> u32 {
        u32::from_le_bytes([
            self.read_byte(offset),
            self.read_byte(offset + 1),
            self.read_byte(offset + 2),
            self.read_byte(offset + 3),
        ])
    }

    /// Reads a little-endian 64-bit value at `offset`.
    pub fn read_u64(&self, offset: u64) -> u64 {
        let lo = self.read_u32(offset) as u64;
        let hi = self.read_u32(offset + 4) as u64;
        lo | (hi << 32)
    }

    /// Writes a little-endian 16-bit value at `offset`.
    pub fn write_u16(&mut self, offset: u64, val: u16) {
        let b = val.to_le_bytes();
        self.write_byte(offset, b[0]);
        self.write_byte(offset + 1, b[1]);
    }

    /// Writes a little-endian 32-bit value at `offset`.
    pub fn write_u32(&mut self, offset: u64, val: u32) {
        let b = val.to_le_bytes();
        for (i, byte) in b.into_iter().enumerate() {
            self.write_byte(offset + i as u64, byte);
        }
    }

    /// Writes a little-endian 64-bit value at `offset`.
    pub fn write_u64(&mut self, offset: u64, val: u64) {
        let b = val.to_le_bytes();
        for (i, byte) in b.into_iter().enumerate() {
            self.write_byte(offset + i as u64, byte);
        }
    }
}
