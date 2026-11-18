//! Direct-Mapped Basic-Block Decode Cache, Macro-Op Fusion & SoftTLB Coherency (`decode_cache.rs`).
//!
//! Accelerates instruction fetch, decode, and execution by caching pre-decoded [`DecodedInstr`]
//! basic blocks (up to [`MAX_BLOCK_INSTRS`] = `16` instructions bounded within a single 4 KiB
//! physical page and ending at any control-flow / CSR / system terminator) alongside pre-fused
//! [`FusedOp`] macro-instructions (`li`, `la`, scaled `slli+add`, and loop `addi+bnez/beqz`).
//!
//! Coherency across `DecodeCache`, per-hart `uITLB`/`uDTLB`, and [`CacheProfiler`](simcore_hw::CacheProfiler)
//! is guaranteed via:
//! 1. **Global Epoch (`fetch_epoch`)**: `O(1)` shootdown on `fence.i`, `sfence.vma`, binary reload,
//!    or stores to physical pages holding cached code or Sv39 page-table entries.
//! 2. **Per-Page Epoch Table (`page_epochs`)**: `O(1)` selective invalidation when a store/AMO writes
//!    to a physical 4 KiB page that contains cached code, avoiding unnecessary flushes on normal
//!    stack/heap data writes.
//! 3. **Hardware Profiler Residency Generations (`hw_tlb_gen`, `l1i_gen`, `l1d_gen`)**: Mathematically
//!    lossless `O(1)` hit accounting whenever no miss or flush has occurred since residency was verified.

use simcore_hw::{Dram, DRAM_BASE};
use simcore_isa::{decode, DecodedInstr, Exception, Instr};

/// Maximum number of pre-decoded instructions stored in a single [`DecodedBlock`].
pub const MAX_BLOCK_INSTRS: usize = 16;

/// Number of direct-mapped slots in [`DecodeCache`] (power of two).
pub const DEFAULT_DECODE_CACHE_SLOTS: usize = 2048;

/// Number of physical 4 KiB page buckets tracked for fine-grained self-modifying code & PTW invalidation.
pub(crate) const PAGE_EPOCH_BUCKETS: usize = 1024;

/// Pre-fused macro-operation inside a [`DecodedBlock`], preserving exact RV64 architectural
/// `instret`, `cycles`, `pc`, and `gpr` semantics while reducing interpreter dispatch overhead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FusedOp {
    /// Unfused canonical RV64 instruction (`1` guest instruction).
    Single(DecodedInstr),
    /// Fused `lui rd, hi` + `addi/addiw rd, rd, lo` (`rd != 0`, `2` guest instructions).
    LiConst {
        /// Destination register (`1..31`).
        rd: u8,
        /// Pre-evaluated 64-bit constant written to `rd`.
        val: u64,
        /// Byte length of the leading `lui` (`2` or `4`).
        len1: u8,
        /// Byte length of the trailing `addi`/`addiw` (`2` or `4`).
        len2: u8,
    },
    /// Fused `auipc rd, hi` + `addi rd, rd, lo` (`rd != 0`, `2` guest instructions).
    AuipcAddi {
        /// Destination register (`1..31`).
        rd: u8,
        /// Pre-summed PC-relative offset `hi + lo`.
        delta: u64,
        /// Byte length of the leading `auipc` (`4`).
        len1: u8,
        /// Byte length of the trailing `addi` (`2` or `4`).
        len2: u8,
    },
    /// Fused `slli rd, rs1, shamt` + `add rd, rd, rs2` (`rd != 0 && rd != rs2`, `2` guest instructions).
    ShiftLeftAdd {
        /// Destination register (`1..31`).
        rd: u8,
        /// Shifted source register.
        rs1: u8,
        /// Added base register (`!= rd`).
        rs2: u8,
        /// Shift amount (`0..64`).
        shamt: u8,
        /// Byte length of the leading `slli` (`2` or `4`).
        len1: u8,
        /// Byte length of the trailing `add` (`2` or `4`).
        len2: u8,
    },
    /// Fused `addi rd, rd, imm` + `bne/beq rd, zero, offset` (`rd != 0`, `2` guest instructions).
    AddiBranchZero {
        /// Induction register (`1..31`).
        rd: u8,
        /// Signed immediate added to `rd`.
        imm: i64,
        /// Signed byte offset relative to the branch instruction (`cur_pc + len1`).
        branch_offset: i64,
        /// `true` for `bnez` (`!= 0`), `false` for `beqz` (`== 0`).
        is_bne: bool,
        /// Byte length of the leading `addi` (`2` or `4`).
        len1: u8,
        /// Byte length of the trailing branch (`2` or `4`).
        len2: u8,
    },
}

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
    /// `l1i_gen` value at which all cache lines spanned by `instrs[0..len]` were verified resident in L1-I.
    pub verified_l1i_gen: u64,
    /// Number of valid canonical instructions in `instrs` (`1..=MAX_BLOCK_INSTRS`).
    pub len: u8,
    /// Number of valid entries in `fused` (`1..=len`).
    pub fused_len: u8,
    /// Number of fused 2-into-1 macro-op pairs inside `fused`.
    pub fused_pairs: u8,
    /// Total byte span of `instrs[0..len]` (`2..=64`).
    pub total_bytes: u8,
    /// Pre-decoded canonical RV64IMAC+B+Zicond instructions.
    pub instrs: [DecodedInstr; MAX_BLOCK_INSTRS],
    /// Pre-fused macro-operation stream used by the coupled fast-path superloop.
    pub fused: [FusedOp; MAX_BLOCK_INSTRS],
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
            verified_l1i_gen: 0,
            len: 0,
            fused_len: 0,
            fused_pairs: 0,
            total_bytes: 0,
            instrs: [dummy; MAX_BLOCK_INSTRS],
            fused: [FusedOp::Single(dummy); MAX_BLOCK_INSTRS],
        }
    }
}

fn compile_macro_fusions(block: &mut DecodedBlock) -> u8 {
    let len = block.len as usize;
    let mut i = 0usize;
    let mut f_idx = 0usize;
    let mut pairs = 0u8;

    while i < len {
        let d0 = block.instrs[i];
        if i + 1 < len {
            let d1 = block.instrs[i + 1];
            let fused_pair = match (d0.op, d1.op) {
                (
                    Instr::Lui { rd: r1, imm: hi },
                    Instr::Addi {
                        rd: r2,
                        rs1: s1,
                        imm: lo,
                    },
                ) if r1 != 0 && r1 == r2 && r1 == s1 => Some(FusedOp::LiConst {
                    rd: r1,
                    val: (hi as u64).wrapping_add(lo as u64),
                    len1: d0.len,
                    len2: d1.len,
                }),
                (
                    Instr::Lui { rd: r1, imm: hi },
                    Instr::Addiw {
                        rd: r2,
                        rs1: s1,
                        imm: lo,
                    },
                ) if r1 != 0 && r1 == r2 && r1 == s1 => Some(FusedOp::LiConst {
                    rd: r1,
                    val: ((hi as u32).wrapping_add(lo as u32) as i32 as i64) as u64,
                    len1: d0.len,
                    len2: d1.len,
                }),
                (
                    Instr::Auipc { rd: r1, imm: hi },
                    Instr::Addi {
                        rd: r2,
                        rs1: s1,
                        imm: lo,
                    },
                ) if r1 != 0 && r1 == r2 && r1 == s1 => Some(FusedOp::AuipcAddi {
                    rd: r1,
                    delta: (hi as u64).wrapping_add(lo as u64),
                    len1: d0.len,
                    len2: d1.len,
                }),
                (
                    Instr::Slli {
                        rd: r1,
                        rs1: s1,
                        shamt,
                    },
                    Instr::Add {
                        rd: r2,
                        rs1: a1,
                        rs2: a2,
                    },
                ) if r1 != 0
                    && r1 == r2
                    && ((a1 == r1 && a2 != r1) || (a2 == r1 && a1 != r1)) =>
                {
                    let addend = if a1 == r1 { a2 } else { a1 };
                    Some(FusedOp::ShiftLeftAdd {
                        rd: r1,
                        rs1: s1,
                        rs2: addend,
                        shamt: shamt & 0x3F,
                        len1: d0.len,
                        len2: d1.len,
                    })
                }
                (
                    Instr::Addi {
                        rd: r1,
                        rs1: s1,
                        imm,
                    },
                    Instr::Bne {
                        rs1: b1,
                        rs2: b2,
                        offset,
                    },
                ) if r1 != 0 && r1 == s1 && ((b1 == r1 && b2 == 0) || (b2 == r1 && b1 == 0)) => {
                    Some(FusedOp::AddiBranchZero {
                        rd: r1,
                        imm,
                        branch_offset: offset,
                        is_bne: true,
                        len1: d0.len,
                        len2: d1.len,
                    })
                }
                (
                    Instr::Addi {
                        rd: r1,
                        rs1: s1,
                        imm,
                    },
                    Instr::Beq {
                        rs1: b1,
                        rs2: b2,
                        offset,
                    },
                ) if r1 != 0 && r1 == s1 && ((b1 == r1 && b2 == 0) || (b2 == r1 && b1 == 0)) => {
                    Some(FusedOp::AddiBranchZero {
                        rd: r1,
                        imm,
                        branch_offset: offset,
                        is_bne: false,
                        len1: d0.len,
                        len2: d1.len,
                    })
                }
                _ => None,
            };

            if let Some(fop) = fused_pair {
                block.fused[f_idx] = fop;
                f_idx += 1;
                pairs += 1;
                i += 2;
                continue;
            }
        }

        block.fused[f_idx] = FusedOp::Single(d0);
        f_idx += 1;
        i += 1;
    }

    block.fused_len = f_idx as u8;
    block.fused_pairs = pairs;
    pairs
}

/// Direct-mapped Basic-Block Decode Cache and fast-path coherency tracker.
#[derive(Debug, Clone)]
pub struct DecodeCache {
    enabled: bool,
    slot_mask: usize,
    pub(crate) slots: Vec<DecodedBlock>,
    fetch_epoch: u64,
    page_epochs: Vec<u64>,
    page_has_code: Vec<bool>,
    pub(crate) pt_pages: Vec<bool>,
    pub(crate) hw_tlb_gen: u64,
    pub(crate) l1i_gen: u64,
    pub(crate) l1d_gen: u64,
    pub(crate) mru_l1d_line: u64,
    pub(crate) mru_l1d_dirty: bool,
    pub(crate) mru_l1d_gen: u64,
    fused_pairs_built: u64,
    pub(crate) fused_pairs_executed: u64,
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
            pt_pages: vec![false; PAGE_EPOCH_BUCKETS],
            hw_tlb_gen: 1,
            l1i_gen: 1,
            l1d_gen: 1,
            mru_l1d_line: u64::MAX,
            mru_l1d_dirty: false,
            mru_l1d_gen: 0,
            fused_pairs_built: 0,
            fused_pairs_executed: 0,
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

    /// Returns the total number of fused 2-instruction macro-ops constructed across built blocks.
    #[inline]
    pub const fn fused_pairs_built(&self) -> u64 {
        self.fused_pairs_built
    }

    /// Returns the total number of fused 2-instruction macro-ops retired via the fast-path superloop.
    #[inline]
    pub const fn fused_pairs_executed(&self) -> u64 {
        self.fused_pairs_executed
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

    /// Returns `true` if physical page `(paddr >> 12)` currently holds cached instructions or PTEs.
    #[inline]
    pub(crate) fn is_special_phys_page(&self, paddr: u64) -> bool {
        let b = ((paddr >> 12) as usize) & (PAGE_EPOCH_BUCKETS - 1);
        self.page_has_code[b] || self.pt_pages[b]
    }

    #[inline]
    pub(crate) const fn slot_index(&self, paddr: u64) -> usize {
        ((paddr >> 1) as usize) & self.slot_mask
    }

    /// Bumps `hw_tlb_gen` when `TlbProfiler` flushes or misses.
    #[inline]
    pub(crate) fn bump_tlb_gen(&mut self) {
        self.hw_tlb_gen = self.hw_tlb_gen.wrapping_add(1);
    }

    /// Bumps `l1i_gen` when `L1-I` flushes or misses.
    #[inline]
    pub(crate) fn bump_l1i_gen(&mut self) {
        self.l1i_gen = self.l1i_gen.wrapping_add(1);
    }

    /// Bumps `l1d_gen` when `L1-D` flushes or misses.
    #[inline]
    pub(crate) fn bump_l1d_gen(&mut self) {
        self.l1d_gen = self.l1d_gen.wrapping_add(1);
    }

    /// Invalidates transient `SoftTlb` / MRU profiler assumptions without counting a guest code invalidation.
    #[inline]
    pub(crate) fn sync_host_boundary(&mut self) {
        self.hw_tlb_gen = self.hw_tlb_gen.wrapping_add(1);
        self.l1i_gen = self.l1i_gen.wrapping_add(1);
        self.l1d_gen = self.l1d_gen.wrapping_add(1);
        self.mru_l1d_gen = 0;
    }

    /// Invalidates all cached basic blocks & `SoftTlb` epochs in `O(1)` (`fence.i`, `sfence.vma`, binary reload).
    pub fn invalidate_all(&mut self) {
        self.fetch_epoch = self.fetch_epoch.wrapping_add(1);
        self.page_has_code.fill(false);
        self.pt_pages.fill(false);
        self.sync_host_boundary();
        self.stats.invalidations += 1;
    }

    /// Invalidates cached blocks (and `SoftTlb` epochs if code or PTE pages were touched) on `[paddr .. paddr + width)`.
    #[inline]
    pub fn notify_phys_write(&mut self, paddr: u64, width: u64) {
        if !self.enabled {
            return;
        }
        let b0 = ((paddr >> 12) as usize) & (PAGE_EPOCH_BUCKETS - 1);
        if self.page_has_code[b0] {
            self.page_epochs[b0] = self.page_epochs[b0].wrapping_add(1);
            self.page_has_code[b0] = false;
            self.fetch_epoch = self.fetch_epoch.wrapping_add(1);
            self.stats.invalidations += 1;
        }
        if self.pt_pages[b0] {
            self.pt_pages[b0] = false;
            self.fetch_epoch = self.fetch_epoch.wrapping_add(1);
        }

        let end_paddr = paddr.wrapping_add(width.saturating_sub(1));
        let b1 = ((end_paddr >> 12) as usize) & (PAGE_EPOCH_BUCKETS - 1);
        if b1 != b0 {
            if self.page_has_code[b1] {
                self.page_epochs[b1] = self.page_epochs[b1].wrapping_add(1);
                self.page_has_code[b1] = false;
                self.fetch_epoch = self.fetch_epoch.wrapping_add(1);
                self.stats.invalidations += 1;
            }
            if self.pt_pages[b1] {
                self.pt_pages[b1] = false;
                self.fetch_epoch = self.fetch_epoch.wrapping_add(1);
            }
        }
    }

    /// Resets all cached blocks and zeroes `stats`.
    pub fn reset(&mut self) {
        self.fetch_epoch = self.fetch_epoch.wrapping_add(1);
        self.page_has_code.fill(false);
        self.pt_pages.fill(false);
        self.sync_host_boundary();
        self.fused_pairs_built = 0;
        self.fused_pairs_executed = 0;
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

    #[inline]
    fn build_block_into_slot(
        &mut self,
        dram: &Dram,
        paddr: u64,
        slot_idx: usize,
        bucket: usize,
        g_epoch: u64,
        p_epoch: u64,
    ) -> Result<(), Exception> {
        let dram_bytes = dram.as_slice();
        let dram_len = dram_bytes.len();
        let start_page = paddr >> 12;

        let mut block = DecodedBlock {
            valid: true,
            start_paddr: paddr,
            global_epoch: g_epoch,
            page_epoch: p_epoch,
            verified_l1i_gen: 0,
            len: 0,
            fused_len: 0,
            fused_pairs: 0,
            total_bytes: 0,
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
                    return Err(Exception::InstructionAccessFault);
                }
                break;
            }

            match decode(&dram_bytes[off..off + needed_len]) {
                Ok(decoded) => {
                    block.instrs[i] = decoded;
                    block.len += 1;
                    block.total_bytes = block.total_bytes.wrapping_add(decoded.len);
                    cur_pa += decoded.len as u64;
                    if decoded.op.is_terminator() {
                        break;
                    }
                }
                Err(exc) => {
                    if i == 0 {
                        return Err(exc);
                    }
                    break;
                }
            }
        }

        let pairs = compile_macro_fusions(&mut block);
        self.fused_pairs_built = self.fused_pairs_built.wrapping_add(pairs as u64);
        self.page_has_code[bucket] = true;
        self.slots[slot_idx] = block;
        self.stats.blocks_built += 1;
        Ok(())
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

        self.stats.misses += 1;
        self.build_block_into_slot(dram, paddr, slot_idx, bucket, g_epoch, p_epoch)?;
        let built = &self.slots[slot_idx];
        Ok((slot_idx, built.instrs[0], built.len, g_epoch, p_epoch))
    }

    /// Zero-copy block lookup by reference for the coupled superloop (`None` on miss).
    #[inline(always)]
    pub(crate) fn lookup_block_slot(&self, paddr: u64) -> Option<usize> {
        let slot_idx = self.slot_index(paddr);
        let bucket = ((paddr >> 12) as usize) & (PAGE_EPOCH_BUCKETS - 1);
        let b = &self.slots[slot_idx];
        if b.valid
            && b.start_paddr == paddr
            && b.global_epoch == self.fetch_epoch
            && b.page_epoch == self.page_epochs[bucket]
            && b.len > 0
        {
            Some(slot_idx)
        } else {
            None
        }
    }

    /// Ensures the block at `paddr` is built in its slot (`returns (slot_idx, was_hit)`).
    #[inline]
    pub(crate) fn ensure_block_slot(
        &mut self,
        dram: &Dram,
        paddr: u64,
    ) -> Result<(usize, bool), Exception> {
        if let Some(slot_idx) = self.lookup_block_slot(paddr) {
            return Ok((slot_idx, true));
        }
        let slot_idx = self.slot_index(paddr);
        let bucket = ((paddr >> 12) as usize) & (PAGE_EPOCH_BUCKETS - 1);
        let p_epoch = self.page_epochs[bucket];
        let g_epoch = self.fetch_epoch;
        self.build_block_into_slot(dram, paddr, slot_idx, bucket, g_epoch, p_epoch)?;
        Ok((slot_idx, false))
    }

    /// Marks `slot_idx`'s block as verified resident in `L1-I` for generation `gen_val`.
    #[inline]
    pub(crate) fn mark_block_l1i_verified(
        &mut self,
        slot_idx: usize,
        start_paddr: u64,
        gen_val: u64,
    ) {
        if let Some(b) = self.slots.get_mut(slot_idx) {
            if b.valid && b.start_paddr == start_paddr {
                b.verified_l1i_gen = gen_val;
            }
        }
    }

    /// Rolls back a newly-built block slot if instruction `0` bailed out before retiring,
    /// allowing `step_hart_once` -> `fetch_or_build` to account the miss cleanly.
    #[inline]
    pub(crate) fn discard_unretired_new_slot(&mut self, slot_idx: usize) {
        if let Some(b) = self.slots.get_mut(slot_idx) {
            if b.valid {
                let pairs = b.fused_pairs as u64;
                b.valid = false;
                self.fused_pairs_built = self.fused_pairs_built.saturating_sub(pairs);
                self.stats.blocks_built = self.stats.blocks_built.saturating_sub(1);
            }
        }
    }
}
