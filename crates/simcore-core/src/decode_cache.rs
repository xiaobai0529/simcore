//! Direct-Mapped Basic-Block Decode Cache (`decode_cache.rs`).
//!
//! Accelerates instruction fetch & decode by caching pre-decoded [`DecodedInstr`] basic blocks
//! (up to [`MAX_BLOCK_INSTRS`] = `16` instructions bounded within a single 4 KiB physical page
//! and ending at any control-flow / CSR / system terminator).
//!
//! Coherency is guaranteed via:
//! 1. **Global Epoch (`fetch_epoch`)**: `O(1)` invalidation on `fence.i`, `sfence.vma`, or binary reload.
//! 2. **Per-Page Epoch Table (`page_epochs`)**: `O(1)` selective invalidation when a store/AMO writes
//!    to a physical 4 KiB page that contains cached code, avoiding unnecessary flushes on normal
//!    stack/heap data writes.

use simcore_hw::{Dram, DRAM_BASE};
use simcore_isa::{decode, DecodedInstr, Exception, Instr};

/// Maximum number of pre-decoded instructions stored in a single [`DecodedBlock`].
pub const MAX_BLOCK_INSTRS: usize = 16;

/// Number of direct-mapped slots in [`DecodeCache`] (power of two).
pub const DEFAULT_DECODE_CACHE_SLOTS: usize = 2048;

/// Number of physical 4 KiB page buckets tracked for fine-grained self-modifying code invalidation.
const PAGE_EPOCH_BUCKETS: usize = 1024;

/// Hit, miss, and invalidation statistics for the Basic-Block Decode Cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecodeCacheStats {
    /// Instructions served directly from cached [`DecodedBlock`]s without re-decoding.
    pub hits: u64,
    /// Cold or invalidated instruction fetches that required building a block.
    pub misses: u64,
    /// Total invalidation events (`fence.i`, `sfence.vma`, or stores to cached code pages).
    pub invalidations: u64,
    /// Number of basic blocks constructed and inserted into the table.
    pub blocks_built: u64,
}

impl DecodeCacheStats {
    /// Returns the decode cache hit rate in `[0.0, 1.0]`.
    #[inline]
    pub fn hit_rate(&self) -> f64 {
        let total = self.hits + self.misses;
        if total == 0 {
            0.0
        } else {
            (self.hits as f64) / (total as f64)
        }
    }
}

/// Inline pre-decoded basic block residing within a single 4 KiB physical DRAM page.
#[derive(Debug, Clone, Copy)]
pub struct DecodedBlock {
    /// Whether this slot currently holds a populated block.
    pub valid: bool,
    /// Starting physical address of instruction `0`.
    pub start_paddr: u64,
    /// Global `fetch_epoch` at block creation time.
    pub global_epoch: u64,
    /// Per-page epoch for `(start_paddr >> 12)` at block creation time.
    pub page_epoch: u64,
    /// Number of valid instructions in `instrs` (`1..=MAX_BLOCK_INSTRS`).
    pub len: u8,
    /// Pre-decoded canonical RV64IMAC instructions.
    pub instrs: [DecodedInstr; MAX_BLOCK_INSTRS],
}

impl Default for DecodedBlock {
    fn default() -> Self {
        let dummy = DecodedInstr {
            op: Instr::Addi {
                rd: 0,
                rs1: 0,
                imm: 0,
            },
            raw: 0x0000_0013,
            len: 4,
        };
        Self {
            valid: false,
            start_paddr: 0,
            global_epoch: 0,
            page_epoch: 0,
            len: 0,
            instrs: [dummy; MAX_BLOCK_INSTRS],
        }
    }
}

/// Direct-mapped Basic-Block Decode Cache.
#[derive(Debug, Clone)]
pub struct DecodeCache {
    enabled: bool,
    slot_mask: usize,
    slots: Vec<DecodedBlock>,
    fetch_epoch: u64,
    page_epochs: Vec<u64>,
    page_has_code: Vec<bool>,
    /// Cumulative telemetry counters.
    pub stats: DecodeCacheStats,
}

impl DecodeCache {
    /// Creates a new `DecodeCache` with default `2048` direct-mapped slots.
    pub fn new(enabled: bool) -> Self {
        Self::with_slots(enabled, DEFAULT_DECODE_CACHE_SLOTS)
    }

    /// Creates a `DecodeCache` with `num_slots` (rounded up to a power of two).
    pub fn with_slots(enabled: bool, num_slots: usize) -> Self {
        let cap = num_slots.max(16).next_power_of_two();
        Self {
            enabled,
            slot_mask: cap - 1,
            slots: vec![DecodedBlock::default(); cap],
            fetch_epoch: 1,
            page_epochs: vec![1; PAGE_EPOCH_BUCKETS],
            page_has_code: vec![false; PAGE_EPOCH_BUCKETS],
            stats: DecodeCacheStats::default(),
        }
    }

    /// Returns whether the Basic-Block Decode Cache is enabled.
    #[inline]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Enables or disables the Decode Cache at runtime (flushing entries when toggled).
    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled != enabled {
            self.enabled = enabled;
            self.invalidate_all();
        }
    }

    /// Returns the current global `fetch_epoch`.
    #[inline]
    pub const fn fetch_epoch(&self) -> u64 {
        self.fetch_epoch
    }

    /// Returns the current page epoch for `paddr`.
    #[inline]
    pub fn page_epoch_for(&self, paddr: u64) -> u64 {
        let bucket = ((paddr >> 12) as usize) & (PAGE_EPOCH_BUCKETS - 1);
        self.page_epochs[bucket]
    }

    #[inline]
    const fn slot_index(&self, paddr: u64) -> usize {
        ((paddr >> 1) as usize) & self.slot_mask
    }

    /// Invalidates all cached basic blocks in `O(1)` (`fence.i`, `sfence.vma`, binary reload).
    pub fn invalidate_all(&mut self) {
        self.fetch_epoch = self.fetch_epoch.wrapping_add(1);
        self.page_has_code.fill(false);
        self.stats.invalidations += 1;
    }

    /// Invalidates cached blocks on the physical 4 KiB page touched by a store `[paddr .. paddr + width)`.
    #[inline]
    pub fn notify_phys_write(&mut self, paddr: u64, width: u64) {
        if !self.enabled {
            return;
        }
        let b0 = ((paddr >> 12) as usize) & (PAGE_EPOCH_BUCKETS - 1);
        if self.page_has_code[b0] {
            self.page_epochs[b0] = self.page_epochs[b0].wrapping_add(1);
            self.page_has_code[b0] = false;
            self.stats.invalidations += 1;
        }
        let end_paddr = paddr.wrapping_add(width.saturating_sub(1));
        let b1 = ((end_paddr >> 12) as usize) & (PAGE_EPOCH_BUCKETS - 1);
        if b1 != b0 && self.page_has_code[b1] {
            self.page_epochs[b1] = self.page_epochs[b1].wrapping_add(1);
            self.page_has_code[b1] = false;
            self.stats.invalidations += 1;
        }
    }

    /// Resets all cached blocks and zeroes `stats`.
    pub fn reset(&mut self) {
        self.fetch_epoch = self.fetch_epoch.wrapping_add(1);
        self.page_has_code.fill(false);
        self.stats = DecodeCacheStats::default();
    }

    /// Attempts to read sequential instruction `instr_idx` from `slot` if `start_paddr` and epochs match.
    #[inline]
    pub fn try_step_cursor(
        &mut self,
        slot: usize,
        expected_block_start_paddr: u64,
        instr_idx: u8,
        expected_global_epoch: u64,
        expected_page_epoch: u64,
        current_paddr: u64,
    ) -> Option<(DecodedInstr, bool)> {
        if !self.enabled || expected_global_epoch != self.fetch_epoch {
            return None;
        }
        let bucket = ((current_paddr >> 12) as usize) & (PAGE_EPOCH_BUCKETS - 1);
        if expected_page_epoch != self.page_epochs[bucket] {
            return None;
        }
        let block = self.slots.get(slot)?;
        if !block.valid
            || block.start_paddr != expected_block_start_paddr
            || block.global_epoch != self.fetch_epoch
            || block.page_epoch != expected_page_epoch
            || instr_idx >= block.len
        {
            return None;
        }
        let decoded = block.instrs[instr_idx as usize];
        let has_more = (instr_idx + 1) < block.len;
        self.stats.hits += 1;
        Some((decoded, has_more))
    }

    /// Looks up or builds a [`DecodedBlock`] starting at `paddr` inside `dram` (within a single 4 KiB page).
    ///
    /// Returns `(slot_idx, first_instr, block_len, global_epoch, page_epoch)`.
    pub fn fetch_or_build(
        &mut self,
        dram: &Dram,
        paddr: u64,
    ) -> Result<(usize, DecodedInstr, u8, u64, u64), Exception> {
        let slot_idx = self.slot_index(paddr);
        let bucket = ((paddr >> 12) as usize) & (PAGE_EPOCH_BUCKETS - 1);
        let p_epoch = self.page_epochs[bucket];
        let g_epoch = self.fetch_epoch;

        let existing = &self.slots[slot_idx];
        if existing.valid
            && existing.start_paddr == paddr
            && existing.global_epoch == g_epoch
            && existing.page_epoch == p_epoch
            && existing.len > 0
        {
            let first = existing.instrs[0];
            let len = existing.len;
            self.stats.hits += 1;
            return Ok((slot_idx, first, len, g_epoch, p_epoch));
        }

        // Decode Cache miss: build a new basic block up to MAX_BLOCK_INSTRS within the same 4 KiB page.
        self.stats.misses += 1;
        let dram_bytes = dram.as_slice();
        let dram_len = dram_bytes.len();
        let start_page = paddr >> 12;

        let mut block = DecodedBlock {
            valid: true,
            start_paddr: paddr,
            global_epoch: g_epoch,
            page_epoch: p_epoch,
            len: 0,
            ..DecodedBlock::default()
        };

        let mut cur_pa = paddr;
        for i in 0..MAX_BLOCK_INSTRS {
            if cur_pa < DRAM_BASE {
                if i == 0 {
                    return Err(Exception::InstructionAccessFault);
                }
                break;
            }
            let off = (cur_pa - DRAM_BASE) as usize;
            if off + 2 > dram_len {
                if i == 0 {
                    return Err(Exception::InstructionAccessFault);
                }
                break;
            }

            let lo16 = u16::from_le_bytes([dram_bytes[off], dram_bytes[off + 1]]);
            let needed_len = if (lo16 & 0b11) != 0b11 { 2usize } else { 4usize };

            // Stop lookahead if instruction crosses a 4 KiB page boundary or end of DRAM.
            if ((cur_pa + (needed_len as u64) - 1) >> 12) != start_page || off + needed_len > dram_len
            {
                if i == 0 {
                    // Caller's uncached cross-page path will handle exact page-boundary semantics.
                    return Err(Exception::InstructionAccessFault);
                }
                break;
            }

            match decode(&dram_bytes[off..off + needed_len]) {
                Ok(decoded) => {
                    block.instrs[i] = decoded;
                    block.len += 1;
                    cur_pa += decoded.len as u64;
                    if decoded.op.is_terminator() {
                        break;
                    }
                }
                Err(exc) => {
                    if i == 0 {
                        return Err(exc);
                    }
                    // Do not fault speculatively on unreachable bytes past an earlier instruction;
                    // truncate the block before the invalid encoding.
                    break;
                }
            }
        }

        self.page_has_code[bucket] = true;
        self.slots[slot_idx] = block;
        self.stats.blocks_built += 1;
        Ok((slot_idx, block.instrs[0], block.len, g_epoch, p_epoch))
    }
}
