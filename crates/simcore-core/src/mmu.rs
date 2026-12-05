//! Sv39 & Sv48 Hardware MMU & Non-Intrusive OS Page Table Inspector (`mmu.rs`).
//!
//! Implements the RISC-V Privileged Architecture (v1.12) Sv39 (3-level, 39-bit VA) and Sv48
//! (4-level, 48-bit VA) virtual-to-physical address translation pipelines:
//! - Canonical sign-extension verification (`Sv39`: `[63:39] == bit 38`; `Sv48`: `[63:48] == bit 47`)
//! - 3-level / 4-level hardware Page Table Walk (`512 GiB` terapages, `1 GiB` gigapages,
//!   `2 MiB` megapages, and `4 KiB` base pages)
//! - Misaligned superpage detection (`PPN` low bits non-zero)
//! - Full permission enforcement (`V`, `R/W/X`, `U`, `mstatus.SUM`, `mstatus.MXR`, `mstatus.MPRV`)
//! - Hardware atomic `A` (Accessed) and `D` (Dirty) PTE flag updates
//! - Integration with [`SystemBus`] `TlbProfiler` (`record_tlb_lookup`)
//! - Side-effect-free [`inspect_sv39_page_table`] coalescing mapped virtual address regions for
//!   both `Sv39` and `Sv48` (`GET /api/pagetable` and CLI `inspect`).

use simcore_hw::{
    check_pmp_access, decode_pmp_range, extract_pmp_cfg, BusAccessKind, Dram, PmpUnit, SystemBus,
    DRAM_BASE, PMP_L, PMP_NUM_ENTRIES, PMP_R, PMP_W, PMP_X, PRIV_MACHINE,
};
use simcore_isa::{
    Exception, PrivMode, SATP_MODE_BARE, SATP_MODE_SHIFT, SATP_MODE_SV39, SATP_MODE_SV48,
    SATP_PPN_MASK, STATUS_MPP_MASK, STATUS_MPP_SHIFT, STATUS_MPRV, STATUS_MXR, STATUS_SUM,
};

/// Sv39 PTE Bit 0: Valid (`V`).
pub const PTE_V: u64 = 1 << 0;
/// Sv39 PTE Bit 1: Readable (`R`).
pub const PTE_R: u64 = 1 << 1;
/// Sv39 PTE Bit 2: Writable (`W`).
pub const PTE_W: u64 = 1 << 2;
/// Sv39 PTE Bit 3: Executable (`X`).
pub const PTE_X: u64 = 1 << 3;
/// Sv39 PTE Bit 4: User-mode accessible (`U`).
pub const PTE_U: u64 = 1 << 4;
/// Sv39 PTE Bit 5: Global mapping (`G`).
pub const PTE_G: u64 = 1 << 5;
/// Sv39 PTE Bit 6: Accessed (`A`).
pub const PTE_A: u64 = 1 << 6;
/// Sv39 PTE Bit 7: Dirty (`D`).
pub const PTE_D: u64 = 1 << 7;

/// Reserved upper bits in a standard Sv39/Sv48 PTE (`[63:54]` when Svnapot/Svpbmt are absent).
const PTE_RESERVED_HIGH_MASK: u64 = 0xFFC0_0000_0000_0000;
/// Bits reserved (`D`, `A`, `U`) in non-leaf (`V=1, R=0, W=0, X=0`) Sv39/Sv48 PTEs.
const PTE_NONLEAF_RESERVED_MASK: u64 = PTE_D | PTE_A | PTE_U;

/// Memory access intent passed to the Sv39 MMU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MmuAccessKind {
    /// Instruction fetch (`InstructionPageFault` / `InstructionAccessFault`).
    Fetch,
    /// Data load or `LR` (`LoadPageFault` / `LoadAccessFault`).
    Load,
    /// Data store, `SC`, or `AMO` (`StorePageFault` / `StoreAccessFault`).
    Store,
}

impl MmuAccessKind {
    /// Returns the architectural Sv39 Page Fault exception corresponding to this access kind.
    #[inline]
    pub const fn page_fault(self) -> Exception {
        match self {
            Self::Fetch => Exception::InstructionPageFault,
            Self::Load => Exception::LoadPageFault,
            Self::Store => Exception::StorePageFault,
        }
    }

    /// Returns the architectural Physical Access Fault exception corresponding to this access kind.
    #[inline]
    pub const fn access_fault(self) -> Exception {
        match self {
            Self::Fetch => Exception::InstructionAccessFault,
            Self::Load => Exception::LoadAccessFault,
            Self::Store => Exception::StoreAccessFault,
        }
    }
}

/// Computes the effective privilege mode for Load/Store/AMO operations, honoring `mstatus.MPRV`.
///
/// Note: Instruction fetches (`MmuAccessKind::Fetch`) NEVER use `MPRV` and always pass `hart.priv_mode`.
#[inline]
pub const fn effective_data_priv(current_priv: PrivMode, mstatus: u64) -> PrivMode {
    if matches!(current_priv, PrivMode::Machine) && (mstatus & STATUS_MPRV) != 0 {
        let mpp = ((mstatus & STATUS_MPP_MASK) >> STATUS_MPP_SHIFT) as u8;
        match PrivMode::from_u8(mpp) {
            Some(p) => p,
            None => PrivMode::User,
        }
    } else {
        current_priv
    }
}

/// Checks whether `vaddr` is a canonical Sv39 virtual address (`bits[63:39]` all equal `bit[38]`).
#[inline]
pub const fn is_canonical_sv39(vaddr: u64) -> bool {
    let sext = (((vaddr << 25) as i64) >> 25) as u64;
    sext == vaddr
}

/// Checks whether `vaddr` is a canonical Sv48 virtual address (`bits[63:48]` all equal `bit[47]`).
#[inline]
pub const fn is_canonical_sv48(vaddr: u64) -> bool {
    let sext = (((vaddr << 16) as i64) >> 16) as u64;
    sext == vaddr
}

/// Extracts the active Virtual Page Number (`27` bits for `Sv39`, `36` bits for `Sv48`).
#[inline]
pub const fn extract_vpn_for_satp(vaddr: u64, satp: u64) -> u64 {
    if (satp >> SATP_MODE_SHIFT) == SATP_MODE_SV48 {
        (vaddr >> 12) & ((1u64 << 36) - 1)
    } else {
        (vaddr >> 12) & ((1u64 << 27) - 1)
    }
}

/// Formats an 8-bit Sv39 PTE flags byte (`DAGUXWRV`) into a fixed 8-character string (e.g. `"DAG-XWRV"`).
pub fn format_pte_flags(flags: u8) -> String {
    const LETTERS: [(u8, char); 8] = [
        (1 << 7, 'D'),
        (1 << 6, 'A'),
        (1 << 5, 'G'),
        (1 << 4, 'U'),
        (1 << 3, 'X'),
        (1 << 2, 'W'),
        (1 << 1, 'R'),
        (1 << 0, 'V'),
    ];
    let mut s = String::with_capacity(8);
    for (mask, ch) in LETTERS {
        if (flags & mask) != 0 {
            s.push(ch);
        } else {
            s.push('-');
        }
    }
    s
}

#[inline]
fn read_pte_phys(dram: &Dram, pte_paddr: u64, kind: MmuAccessKind) -> Result<u64, Exception> {
    if (pte_paddr & 7) != 0 || pte_paddr < DRAM_BASE {
        return Err(kind.access_fault());
    }
    let off = pte_paddr - DRAM_BASE;
    if off.checked_add(8).map_or(true, |end| end > dram.size() as u64) {
        return Err(kind.access_fault());
    }
    dram.read64(off as usize).map_err(|_| kind.access_fault())
}

#[inline]
fn write_pte_phys(
    dram: &mut Dram,
    pte_paddr: u64,
    new_pte: u64,
    kind: MmuAccessKind,
) -> Result<(), Exception> {
    if (pte_paddr & 7) != 0 || pte_paddr < DRAM_BASE {
        return Err(kind.access_fault());
    }
    let off = pte_paddr - DRAM_BASE;
    dram.write64(off as usize, new_pte)
        .map_err(|_| kind.access_fault())
}

/// Translates virtual address `vaddr` to a physical address `paddr` under Bare, Sv39, or Sv48 mode.
///
/// Updates [`TlbProfiler`](simcore_hw::TlbProfiler) via `bus.cache.record_tlb_lookup(vpn, asid)`
/// and atomically sets hardware `A`/`D` bits in physical DRAM on valid Sv39 leaf translations.
pub fn translate_vaddr(
    bus: &mut SystemBus,
    vaddr: u64,
    access_kind: MmuAccessKind,
    effective_priv: PrivMode,
    mstatus: u64,
    satp: u64,
) -> Result<u64, Exception> {
    translate_vaddr_with_pt_track(
        bus,
        vaddr,
        access_kind,
        effective_priv,
        mstatus,
        satp,
        None,
        None,
    )
    .map(|(pa, _)| pa)
}

/// Returns `true` if PMP is inactive (`pmpcfg0 == 0 && pmpcfg2 == 0`) or if the entire 4 KiB
/// physical page `[ppage .. ppage + 4096)` is uniformly permitted by PMP for `(priv_mode_u8, kind)`
/// so `SoftTlb` (`uITLB`/`uDTLB`) may safely cache the page without losing sub-page PMP precision.
pub fn pmp_allows_full_4k_page(
    pmpcfg0: u64,
    pmpcfg2: u64,
    pmpaddr: &[u64; PMP_NUM_ENTRIES],
    ppage: u64,
    priv_mode_u8: u8,
    kind: BusAccessKind,
) -> bool {
    if !PmpUnit::is_any_enabled(pmpcfg0, pmpcfg2) {
        return true;
    }
    let page_start = (ppage & !0xFFF) as u128;
    let page_end = page_start + 4096;

    for idx in 0..PMP_NUM_ENTRIES {
        let cfg = extract_pmp_cfg(pmpcfg0, pmpcfg2, idx);
        let Some((_, region_start, region_end)) = decode_pmp_range(idx, cfg, pmpaddr) else {
            continue;
        };
        if page_end <= region_start || page_start >= region_end {
            continue;
        }
        // If a PMP boundary cuts inside this 4 KiB page, disallow whole-page SoftTLB caching
        // so byte/word-exact `check_pmp_access` runs on every access in this page.
        if page_start < region_start || page_end > region_end {
            return false;
        }
        let locked = (cfg & PMP_L) != 0;
        if priv_mode_u8 == PRIV_MACHINE && !locked {
            return true;
        }
        if (cfg & PMP_R) == 0 && (cfg & PMP_W) != 0 {
            return false;
        }
        return match kind {
            BusAccessKind::Fetch => (cfg & PMP_X) != 0,
            BusAccessKind::Load => (cfg & PMP_R) != 0,
            BusAccessKind::Store => (cfg & PMP_W) != 0,
        };
    }

    priv_mode_u8 == PRIV_MACHINE
}

/// Internal translation helper returning `(paddr, was_tlb_miss)`, enforcing optional active PMP
/// on implicit S-mode page-table walks and optionally marking touched physical page-table buckets.
#[allow(clippy::too_many_arguments)]
pub(crate) fn translate_vaddr_with_pt_track(
    bus: &mut SystemBus,
    vaddr: u64,
    access_kind: MmuAccessKind,
    effective_priv: PrivMode,
    mstatus: u64,
    satp: u64,
    mut pt_buckets: Option<&mut [bool]>,
    pmp_regs: Option<(u64, u64, &[u64; PMP_NUM_ENTRIES])>,
) -> Result<(u64, bool), Exception> {
    let mode = satp >> SATP_MODE_SHIFT;
    if effective_priv == PrivMode::Machine || mode == SATP_MODE_BARE {
        return Ok((vaddr, false));
    }
    let top_level: usize = match mode {
        SATP_MODE_SV39 => {
            if !is_canonical_sv39(vaddr) {
                return Err(access_kind.page_fault());
            }
            2
        }
        SATP_MODE_SV48 => {
            if !is_canonical_sv48(vaddr) {
                return Err(access_kind.page_fault());
            }
            3
        }
        _ => return Err(access_kind.page_fault()),
    };

    let asid = ((satp >> 44) & 0xFFFF) as u16;
    let root_ppn = satp & SATP_PPN_MASK;
    let vpn = [
        (vaddr >> 12) & 0x1FF,
        (vaddr >> 21) & 0x1FF,
        (vaddr >> 30) & 0x1FF,
        (vaddr >> 39) & 0x1FF,
    ];
    let vpn_full = extract_vpn_for_satp(vaddr, satp);

    let mut table_pa = root_ppn << 12;
    for level in (0..=top_level).rev() {
        let pte_pa = table_pa + vpn[level] * 8;
        if let Some((cfg0, cfg2, addrs)) = pmp_regs {
            // Implicit Sv39/Sv48 PTW reads execute with S-mode physical privilege (1).
            if !check_pmp_access(cfg0, cfg2, addrs, pte_pa, 8, 1, BusAccessKind::Load) {
                return Err(access_kind.access_fault());
            }
        }
        if let Some(ref mut buckets) = pt_buckets {
            let b = ((pte_pa >> 12) as usize) & (buckets.len() - 1);
            buckets[b] = true;
        }
        let pte = read_pte_phys(&bus.dram, pte_pa, access_kind)?;

        if (pte & PTE_RESERVED_HIGH_MASK) != 0 {
            return Err(access_kind.page_fault());
        }

        let v = (pte & PTE_V) != 0;
        let r = (pte & PTE_R) != 0;
        let w = (pte & PTE_W) != 0;
        let x = (pte & PTE_X) != 0;
        let u = (pte & PTE_U) != 0;
        let a = (pte & PTE_A) != 0;
        let d = (pte & PTE_D) != 0;

        // Invalid PTE or reserved R=0, W=1 combination
        if !v || (!r && w) {
            return Err(access_kind.page_fault());
        }

        // Pointer to next-level page table (`D`, `A`, `U` reserved and must be zero)
        if !r && !x {
            if level == 0 || (pte & PTE_NONLEAF_RESERVED_MASK) != 0 {
                return Err(access_kind.page_fault());
            }
            let next_ppn = (pte >> 10) & SATP_PPN_MASK;
            table_pa = next_ppn << 12;
            continue;
        }

        // Leaf PTE found at `level` (`3` = 512 GiB, `2` = 1 GiB, `1` = 2 MiB, `0` = 4 KiB)
        // 1. User / Supervisor privilege & SUM check
        match effective_priv {
            PrivMode::User => {
                if !u {
                    return Err(access_kind.page_fault());
                }
            }
            PrivMode::Supervisor => {
                if u {
                    if access_kind == MmuAccessKind::Fetch {
                        // S-mode can NEVER execute instructions from U-mode pages.
                        return Err(Exception::InstructionPageFault);
                    }
                    if (mstatus & STATUS_SUM) == 0 {
                        return Err(access_kind.page_fault());
                    }
                }
            }
            PrivMode::Machine => {}
        }

        // 2. R / W / X & MXR permission check
        let perm_ok = match access_kind {
            MmuAccessKind::Fetch => x,
            MmuAccessKind::Load => r || (x && (mstatus & STATUS_MXR) != 0),
            MmuAccessKind::Store => w,
        };
        if !perm_ok {
            return Err(access_kind.page_fault());
        }

        // 3. Misaligned superpage check (`level > 0` requires low `level * 9` PPN bits == 0)
        let ppn = (pte >> 10) & SATP_PPN_MASK;
        let super_ppn_mask = if level > 0 {
            (1u64 << (level * 9)) - 1
        } else {
            0
        };
        if (ppn & super_ppn_mask) != 0 {
            return Err(access_kind.page_fault());
        }

        // 4. Hardware atomic A / D bit update (subject to PMP Store check when active)
        let need_a = !a;
        let need_d = access_kind == MmuAccessKind::Store && !d;
        if need_a || need_d {
            if let Some((cfg0, cfg2, addrs)) = pmp_regs {
                if !check_pmp_access(cfg0, cfg2, addrs, pte_pa, 8, 1, BusAccessKind::Store) {
                    return Err(access_kind.access_fault());
                }
            }
            let mut updated_pte = pte | PTE_A;
            if access_kind == MmuAccessKind::Store {
                updated_pte |= PTE_D;
            }
            write_pte_phys(&mut bus.dram, pte_pa, updated_pte, access_kind)?;
        }

        // 5. Record TLB lookup in hardware profiler
        let tlb_hit = bus.cache.record_tlb_lookup(vpn_full, asid);

        // 6. Compose final physical address
        let va_off_mask = (1u64 << (12 + level * 9)) - 1;
        let paddr = ((ppn & !super_ppn_mask) << 12) | (vaddr & va_off_mask);
        return Ok((paddr, !tlb_hit));
    }

    Err(access_kind.page_fault())
}

/// Side-effect-free virtual-to-physical translation for debuggers and `disassemble_window`.
pub fn peek_translate_vaddr(
    dram: &Dram,
    vaddr: u64,
    satp: u64,
    effective_priv: PrivMode,
) -> Option<u64> {
    let mode = satp >> SATP_MODE_SHIFT;
    if effective_priv == PrivMode::Machine || mode == SATP_MODE_BARE {
        return Some(vaddr);
    }
    let top_level: usize = match mode {
        SATP_MODE_SV39 if is_canonical_sv39(vaddr) => 2,
        SATP_MODE_SV48 if is_canonical_sv48(vaddr) => 3,
        _ => return None,
    };

    let root_ppn = satp & SATP_PPN_MASK;
    let vpn = [
        (vaddr >> 12) & 0x1FF,
        (vaddr >> 21) & 0x1FF,
        (vaddr >> 30) & 0x1FF,
        (vaddr >> 39) & 0x1FF,
    ];

    let mut table_pa = root_ppn << 12;
    for level in (0..=top_level).rev() {
        let pte_pa = table_pa + vpn[level] * 8;
        let pte = read_pte_phys(dram, pte_pa, MmuAccessKind::Load).ok()?;
        if (pte & PTE_RESERVED_HIGH_MASK) != 0 {
            return None;
        }
        let v = (pte & PTE_V) != 0;
        let r = (pte & PTE_R) != 0;
        let w = (pte & PTE_W) != 0;
        let x = (pte & PTE_X) != 0;
        if !v || (!r && w) {
            return None;
        }
        if !r && !x {
            if level == 0 || (pte & PTE_NONLEAF_RESERVED_MASK) != 0 {
                return None;
            }
            table_pa = ((pte >> 10) & SATP_PPN_MASK) << 12;
            continue;
        }
        let ppn = (pte >> 10) & SATP_PPN_MASK;
        let super_ppn_mask = if level > 0 {
            (1u64 << (level * 9)) - 1
        } else {
            0
        };
        if (ppn & super_ppn_mask) != 0 {
            return None;
        }
        let va_off_mask = (1u64 << (12 + level * 9)) - 1;
        let paddr = ((ppn & !super_ppn_mask) << 12) | (vaddr & va_off_mask);
        return Some(paddr);
    }
    None
}

/// Coalesced virtual memory region discovered by [`inspect_sv39_page_table`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageTableMapping {
    /// Canonical starting virtual address of this mapped range.
    pub va_start: u64,
    /// Starting physical address corresponding to `va_start`.
    pub pa_start: u64,
    /// Total contiguous span in bytes (`4096 * page_count`, `2 MiB * page_count`, or `1 GiB * page_count`).
    pub size_bytes: u64,
    /// Raw low-8-bit PTE flags (`DAGUXWRV`).
    pub flags_raw: u8,
    /// Formatted 8-character PTE permission string (e.g. `"DAG-XWRV"`).
    pub flags_str: String,
    /// Page table leaf level (`3` = 512 GiB terapage, `2` = 1 GiB gigapage, `1` = 2 MiB megapage, `0` = 4 KiB page).
    pub level: u8,
    /// Number of contiguous same-level leaf PTEs coalesced into this entry.
    pub page_count: usize,
}

impl PageTableMapping {
    /// Returns the mapped region size in KiB (`size_bytes / 1024`).
    #[inline]
    pub const fn size_kb(&self) -> u64 {
        self.size_bytes / 1024
    }
}

/// Non-intrusive OS Page Table Inspection Report for `GET /api/pagetable` and CLI `inspect`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageTableReport {
    /// Inspected Hart ID.
    pub hart_id: usize,
    /// Raw `satp` CSR value.
    pub satp: u64,
    /// Active translation mode name (`"Bare"`, `"Sv39"`, or `"Sv48"`).
    pub mode: &'static str,
    /// Address Space Identifier (`satp[59:44]`).
    pub asid: u16,
    /// Root page table Physical Page Number (`satp[43:0]`).
    pub root_ppn: u64,
    /// Total count of valid leaf PTEs discovered before range coalescing.
    pub leaf_pte_count: usize,
    /// Coalesced virtual-to-physical mappings sorted by canonical virtual address order.
    pub mappings: Vec<PageTableMapping>,
}

fn push_or_coalesce_mapping(
    out: &mut Vec<PageTableMapping>,
    va: u64,
    pa: u64,
    page_size: u64,
    flags_raw: u8,
    level: u8,
) {
    if let Some(last) = out.last_mut() {
        if last.level == level
            && last.flags_raw == flags_raw
            && last.va_start.checked_add(last.size_bytes) == Some(va)
            && last.pa_start.checked_add(last.size_bytes) == Some(pa)
        {
            last.size_bytes += page_size;
            last.page_count += 1;
            return;
        }
    }
    out.push(PageTableMapping {
        va_start: va,
        pa_start: pa,
        size_bytes: page_size,
        flags_raw,
        flags_str: format_pte_flags(flags_raw),
        level,
        page_count: 1,
    });
}

#[inline]
const fn canonicalize_va_bits(raw_va: u64, va_bits: u32) -> u64 {
    let sign_bit = 1u64 << (va_bits - 1);
    let mask = (1u64 << va_bits) - 1;
    if (raw_va & sign_bit) != 0 {
        raw_va | !mask
    } else {
        raw_va & mask
    }
}

fn walk_page_table_inspect(
    dram: &Dram,
    table_pa: u64,
    level: u8,
    va_bits: u32,
    va_prefix: u64,
    leaf_count: &mut usize,
    mappings: &mut Vec<PageTableMapping>,
) {
    let shift = 12 + (level as u32) * 9;
    let page_size = 1u64 << shift;

    for idx in 0..512u64 {
        let pte_pa = table_pa.wrapping_add(idx * 8);
        let Ok(pte) = read_pte_phys(dram, pte_pa, MmuAccessKind::Load) else {
            break;
        };
        if (pte & PTE_V) == 0 || (pte & PTE_RESERVED_HIGH_MASK) != 0 {
            continue;
        }
        let r = (pte & PTE_R) != 0;
        let w = (pte & PTE_W) != 0;
        let x = (pte & PTE_X) != 0;
        if !r && w {
            continue;
        }

        let cur_va = va_prefix | (idx << shift);
        let ppn = (pte >> 10) & SATP_PPN_MASK;

        if !r && !x {
            if level > 0 && (pte & PTE_NONLEAF_RESERVED_MASK) == 0 {
                walk_page_table_inspect(
                    dram,
                    ppn << 12,
                    level - 1,
                    va_bits,
                    cur_va,
                    leaf_count,
                    mappings,
                );
            }
        } else {
            // Skip misaligned superpages (`level > 0` requires low `level * 9` PPN bits == 0)
            let super_ppn_mask = if level > 0 {
                (1u64 << ((level as u32) * 9)) - 1
            } else {
                0
            };
            if (ppn & super_ppn_mask) != 0 {
                continue;
            }
            let va = canonicalize_va_bits(cur_va, va_bits);
            let pa = ppn << 12;
            let flags_raw = (pte & 0xFF) as u8;
            *leaf_count += 1;
            push_or_coalesce_mapping(mappings, va, pa, page_size, flags_raw, level);
        }
    }
}

/// Walks the active `satp` root page table in `dram` (`Bare`, `Sv39`, or `Sv48`) without mutating
/// any state or counters, returning a complete [`PageTableReport`].
pub fn inspect_sv39_page_table(dram: &Dram, hart_id: usize, satp: u64) -> PageTableReport {
    let mode_num = satp >> SATP_MODE_SHIFT;
    let asid = ((satp >> 44) & 0xFFFF) as u16;
    let root_ppn = satp & SATP_PPN_MASK;

    let (mode_name, top_level, va_bits) = match mode_num {
        SATP_MODE_SV39 => ("Sv39", 2u8, 39u32),
        SATP_MODE_SV48 => ("Sv48", 3u8, 48u32),
        _ => {
            return PageTableReport {
                hart_id,
                satp,
                mode: "Bare",
                asid,
                root_ppn,
                leaf_pte_count: 0,
                mappings: Vec::new(),
            };
        }
    };

    let mut leaf_pte_count = 0usize;
    let mut mappings = Vec::new();
    walk_page_table_inspect(
        dram,
        root_ppn << 12,
        top_level,
        va_bits,
        0,
        &mut leaf_pte_count,
        &mut mappings,
    );

    PageTableReport {
        hart_id,
        satp,
        mode: mode_name,
        asid,
        root_ppn,
        leaf_pte_count,
        mappings,
    }
}
