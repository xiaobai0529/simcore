//! Physical DRAM (Dynamic Random-Access Memory) subsystem (`dram.rs`).
//!
//! Provides a contiguous, byte-addressable, little-endian physical memory array
//! mapped starting at [`DRAM_BASE`] (`0x8000_0000` on QEMU `virt`).

use crate::{BusError, DRAM_BASE};

/// Default physical DRAM capacity: 16 MiB (`0x0100_0000` bytes).
pub const DEFAULT_DRAM_SIZE: usize = 16 * 1024 * 1024;

/// Contiguous little-endian physical memory backing the simulated RISC-V machine.
///
/// Offsets passed to `Dram` methods are relative to `DRAM_BASE` (`0..self.size()`).
#[derive(Debug, Clone)]
pub struct Dram {
    data: Vec<u8>,
}

impl Default for Dram {
    fn default() -> Self {
        Self::new(DEFAULT_DRAM_SIZE)
    }
}

impl Dram {
    /// Creates a zero-initialized DRAM region of `size` bytes.
    pub fn new(size: usize) -> Self {
        Self {
            data: vec![0u8; size],
        }
    }

    /// Returns the total capacity of DRAM in bytes.
    #[inline]
    pub fn size(&self) -> usize {
        self.data.len()
    }

    /// Resets all bytes in DRAM back to `0`.
    pub fn clear(&mut self) {
        self.data.fill(0);
    }

    /// Returns an immutable view of the entire DRAM buffer.
    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }

    /// Returns a mutable view of the entire DRAM buffer.
    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.data
    }

    /// Returns an immutable sub-slice `[offset .. offset + len]` if within DRAM bounds.
    #[inline]
    pub fn slice(&self, offset: usize, len: usize) -> Option<&[u8]> {
        let end = offset.checked_add(len)?;
        self.data.get(offset..end)
    }

    /// Returns a mutable sub-slice `[offset .. offset + len]` if within DRAM bounds.
    #[inline]
    pub fn slice_mut(&mut self, offset: usize, len: usize) -> Option<&mut [u8]> {
        let end = offset.checked_add(len)?;
        self.data.get_mut(offset..end)
    }

    /// Copies a binary image (kernel binary, ELF segment, DTB, or initramfs) into DRAM at `offset`.
    pub fn load_image(&mut self, offset: usize, data: &[u8]) -> Result<(), String> {
        let end = offset
            .checked_add(data.len())
            .ok_or_else(|| format!("DRAM image load overflow at offset 0x{offset:x}"))?;
        if end > self.data.len() {
            return Err(format!(
                "DRAM image out of bounds: offset 0x{offset:x} + len 0x{:x} > dram size 0x{:x}",
                data.len(),
                self.data.len()
            ));
        }
        self.data[offset..end].copy_from_slice(data);
        Ok(())
    }

    #[inline]
    fn unmapped_err(offset: usize) -> BusError {
        BusError::Unmapped(DRAM_BASE.wrapping_add(offset as u64))
    }

    /// Reads an unsigned 8-bit integer at `offset`.
    #[inline]
    pub fn read8(&self, offset: usize) -> Result<u8, BusError> {
        self.data
            .get(offset)
            .copied()
            .ok_or_else(|| Self::unmapped_err(offset))
    }

    /// Reads a little-endian unsigned 16-bit integer at `offset`.
    #[inline]
    pub fn read16(&self, offset: usize) -> Result<u16, BusError> {
        let bytes = self
            .slice(offset, 2)
            .ok_or_else(|| Self::unmapped_err(offset))?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    /// Reads a little-endian unsigned 32-bit integer at `offset`.
    #[inline]
    pub fn read32(&self, offset: usize) -> Result<u32, BusError> {
        let bytes = self
            .slice(offset, 4)
            .ok_or_else(|| Self::unmapped_err(offset))?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// Reads a little-endian unsigned 64-bit integer at `offset`.
    #[inline]
    pub fn read64(&self, offset: usize) -> Result<u64, BusError> {
        let bytes = self
            .slice(offset, 8)
            .ok_or_else(|| Self::unmapped_err(offset))?;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    /// Writes an unsigned 8-bit integer at `offset`.
    #[inline]
    pub fn write8(&mut self, offset: usize, val: u8) -> Result<(), BusError> {
        let slot = self
            .data
            .get_mut(offset)
            .ok_or_else(|| Self::unmapped_err(offset))?;
        *slot = val;
        Ok(())
    }

    /// Writes a little-endian unsigned 16-bit integer at `offset`.
    #[inline]
    pub fn write16(&mut self, offset: usize, val: u16) -> Result<(), BusError> {
        let dst = self
            .slice_mut(offset, 2)
            .ok_or_else(|| Self::unmapped_err(offset))?;
        dst.copy_from_slice(&val.to_le_bytes());
        Ok(())
    }

    /// Writes a little-endian unsigned 32-bit integer at `offset`.
    #[inline]
    pub fn write32(&mut self, offset: usize, val: u32) -> Result<(), BusError> {
        let dst = self
            .slice_mut(offset, 4)
            .ok_or_else(|| Self::unmapped_err(offset))?;
        dst.copy_from_slice(&val.to_le_bytes());
        Ok(())
    }

    /// Writes a little-endian unsigned 64-bit integer at `offset`.
    #[inline]
    pub fn write64(&mut self, offset: usize, val: u64) -> Result<(), BusError> {
        let dst = self
            .slice_mut(offset, 8)
            .ok_or_else(|| Self::unmapped_err(offset))?;
        dst.copy_from_slice(&val.to_le_bytes());
        Ok(())
    }
}
