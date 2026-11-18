//! RV64IMAC + Zicsr + Zifencei + Privileged Instruction Execution Engine (`exec.rs`).
//!
//! Executes guest instructions for SMP Harts with two coupled modes:
//! 1. **Golden Reference Mode (`enable_decode_cache = false`)**: Pure uncached 3-level Sv39
//!    page-table walk + raw instruction decoding on every step for `DiffTest` lockstep verification.
//! 2. **Coupled SoftTLB + Basic-Block Fast-Path (`enable_decode_cache = true`)**: Per-hart
//!    `uITLB` & read/write `uDTLB` micro-TLBs + `DecodedBlock` burst execution in `run_steps`,
//!    maintaining 100% bit-exact architectural state and `L1-I`/`L1-D`/`L2`/`TLB` profiler stats.

use crate::decode_cache::DecodeCache;
use crate::hart::{BlockCursor, HartState, SoftTlbEntry};
use crate::machine::{MachineConfig, StepTrace, TrapRecord};
use crate::mmu::{
    effective_data_priv, translate_vaddr_with_pt_track, MmuAccessKind,
};
use crate::sbi::{
    handle_sbi_ecall, is_modern_sbi_eid, is_supported_sbi_eid, MachineExit, SbiOutcome,
};
use simcore_hw::{BusAccessKind, BusError, SystemBus, DRAM_BASE};
use simcore_isa::{
    decode, DecodedInstr, Exception, Instr, PrivMode, Trap, CSR_MSTATUS, CSR_SATP, CSR_SSTATUS,
    MIE_MTIE, MIE_STIE, SATP_MODE_SHIFT, SATP_MODE_SV39, STATUS_MXR, STATUS_SUM, STATUS_TVM,
    STATUS_TW,
};

/// QEMU `virt` SiFive Test / Finisher MMIO physical base address (`0x0010_0000`).
pub const SIFIVE_TEST_BASE: u64 = 0x0010_0000;
/// QEMU `virt` SiFive Test / Finisher MMIO region size (`4 KiB`).
pub const SIFIVE_TEST_SIZE: u64 = 0x0000_1000;
/// SiFive Test Finisher magic value indicating clean test PASS (`0x5555`).
pub const SIFIVE_TEST_PASS: u16 = 0x5555;
/// SiFive Test Finisher magic value indicating test FAIL (`0x3333`).
pub const SIFIVE_TEST_FAIL: u16 = 0x3333;
/// SiFive Test Finisher magic value indicating system reset (`0x7777`).
pub const SIFIVE_TEST_RESET: u16 = 0x7777;

const SOFT_TLB_STATUS_MASK: u64 = STATUS_SUM | STATUS_MXR;

/// Outcome of stepping one active hart for a single cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HartStepOutcome {
    /// Hart executed an instruction or took a trap, producing a [`StepTrace`].
    Stepped {
        trace: StepTrace,
        exit: Option<MachineExit>,
    },
    /// Hart remained asleep in `WFI` waiting for an interrupt.
    IdleWfi,
}

/// Outcome of attempting a coupled `uITLB` + `uDTLB` + `DecodedBlock` burst in `Machine::run_steps`.
pub(crate) enum BurstOutcome {
    /// Retired `count >= 1` instructions in a tight register-resident burst.
    Retired {
        count: u64,
        last_pc: u64,
        next_pc: u64,
        priv_mode: PrivMode,
        last_decoded: DecodedInstr,
        last_mem: Option<(u64, bool)>,
    },
    /// Cold cache/TLB miss, pending interrupt, MMIO/CSR/system op, or tight cycle budget -> use `step_hart_once`.
    FallbackSingleStep,
}

#[inline]
const fn map_bus_err_load(err: BusError) -> Exception {
    match err {
        BusError::Misaligned(_) => Exception::LoadAddrMisaligned,
        BusError::Unmapped(_) | BusError::DeviceFault(_) => Exception::LoadAccessFault,
    }
}

#[inline]
const fn map_bus_err_store(err: BusError) -> Exception {
    match err {
        BusError::Misaligned(_) => Exception::StoreAddrMisaligned,
        BusError::Unmapped(_) | BusError::DeviceFault(_) => Exception::StoreAccessFault,
    }
}

#[inline]
const fn fault_tval_for_fetch(exc: Exception, fault_pc: u64) -> u64 {
    match exc {
        Exception::IllegalInstruction(raw) => raw as u64,
        _ => fault_pc,
    }
}

#[inline]
fn decode_sifive_finisher(val: u32) -> Option<MachineExit> {
    let status = (val & 0xFFFF) as u16;
    let code = (val >> 16) as u64;
    match status {
        SIFIVE_TEST_PASS => Some(MachineExit::FinisherPass),
        SIFIVE_TEST_FAIL => Some(MachineExit::FinisherFail {
            code: if code == 0 { 1 } else { code },
        }),
        SIFIVE_TEST_RESET => Some(MachineExit::Shutdown { code }),
        _ => None,
    }
}

#[inline]
fn record_l1i_tracked(bus: &mut SystemBus, dc: &mut DecodeCache, paddr: u64) -> bool {
    let hit = bus.cache.record_access(paddr, BusAccessKind::Fetch);
    if !hit {
        dc.bump_l1i_gen();
    }
    hit
}

#[inline]
fn record_l1d_fast(bus: &mut SystemBus, dc: &mut DecodeCache, paddr: u64, is_write: bool) {
    let line = paddr >> 6;
    if dc.mru_l1d_gen == dc.l1d_gen
        && dc.mru_l1d_line == line
        && (!is_write || dc.mru_l1d_dirty)
        && bus.cache.l1d.config.line_bytes == 64
    {
        bus.cache.l1d.stats.accesses += 1;
        bus.cache.l1d.stats.hits += 1;
        return;
    }
    let kind = if is_write {
        BusAccessKind::Store
    } else {
        BusAccessKind::Load
    };
    let hit = bus.cache.record_access(paddr, kind);
    if !hit {
        dc.bump_l1d_gen();
    }
    if bus.cache.l1d.config.line_bytes == 64 {
        dc.mru_l1d_line = line;
        dc.mru_l1d_dirty = is_write || (dc.mru_l1d_line == line && dc.mru_l1d_dirty && hit);
        dc.mru_l1d_gen = dc.l1d_gen;
    }
}

#[inline]
fn record_tlb_on_soft_hit_step(bus: &mut SystemBus, dc: &mut DecodeCache, vaddr: u64, satp: u64) {
    let vpn_full = (vaddr >> 12) & ((1u64 << 27) - 1);
    let asid = ((satp >> 44) & 0xFFFF) as u16;
    if !bus.cache.record_tlb_lookup(vpn_full, asid) {
        dc.bump_tlb_gen();
    }
}

#[inline]
fn record_tlb_on_soft_hit_burst(
    bus: &mut SystemBus,
    dc: &mut DecodeCache,
    entry: &mut SoftTlbEntry,
    vaddr: u64,
    satp: u64,
) {
    if entry.tlb_gen == dc.hw_tlb_gen {
        bus.cache.tlb.stats.accesses += 1;
        bus.cache.tlb.stats.hits += 1;
        return;
    }
    let vpn_full = (vaddr >> 12) & ((1u64 << 27) - 1);
    let asid = ((satp >> 44) & 0xFFFF) as u16;
    if !bus.cache.record_tlb_lookup(vpn_full, asid) {
        dc.bump_tlb_gen();
    }
    entry.tlb_gen = dc.hw_tlb_gen;
}

#[inline]
fn phys_read_u8(bus: &mut SystemBus, dc: &mut DecodeCache, paddr: u64) -> Result<u8, Exception> {
    if (SIFIVE_TEST_BASE..SIFIVE_TEST_BASE + SIFIVE_TEST_SIZE).contains(&paddr) {
        return Ok(0);
    }
    let dram_end = DRAM_BASE + bus.dram.size() as u64;
    if paddr >= DRAM_BASE && paddr < dram_end {
        let val = bus.dram.as_slice()[(paddr - DRAM_BASE) as usize];
        if dc.is_enabled() {
            record_l1d_fast(bus, dc, paddr, false);
        } else {
            bus.cache.record_access(paddr, BusAccessKind::Load);
        }
        return Ok(val);
    }
    bus.read_u8(paddr, BusAccessKind::Load)
        .map_err(map_bus_err_load)
}

#[inline]
fn phys_read_u16(bus: &mut SystemBus, dc: &mut DecodeCache, paddr: u64) -> Result<u16, Exception> {
    if (SIFIVE_TEST_BASE..SIFIVE_TEST_BASE + SIFIVE_TEST_SIZE).contains(&paddr) {
        return if (paddr & 1) != 0 {
            Err(Exception::LoadAddrMisaligned)
        } else {
            Ok(0)
        };
    }
    let dram_end = DRAM_BASE + bus.dram.size() as u64;
    if (paddr & 1) == 0 && paddr >= DRAM_BASE && paddr + 2 <= dram_end {
        let off = (paddr - DRAM_BASE) as usize;
        let s = bus.dram.as_slice();
        let val = u16::from_le_bytes([s[off], s[off + 1]]);
        if dc.is_enabled() {
            record_l1d_fast(bus, dc, paddr, false);
        } else {
            bus.cache.record_access(paddr, BusAccessKind::Load);
        }
        return Ok(val);
    }
    bus.read_u16(paddr, BusAccessKind::Load)
        .map_err(map_bus_err_load)
}

#[inline]
fn phys_read_u32(bus: &mut SystemBus, dc: &mut DecodeCache, paddr: u64) -> Result<u32, Exception> {
    if (SIFIVE_TEST_BASE..SIFIVE_TEST_BASE + SIFIVE_TEST_SIZE).contains(&paddr) {
        return if (paddr & 3) != 0 {
            Err(Exception::LoadAddrMisaligned)
        } else {
            Ok(0)
        };
    }
    let dram_end = DRAM_BASE + bus.dram.size() as u64;
    if (paddr & 3) == 0 && paddr >= DRAM_BASE && paddr + 4 <= dram_end {
        let off = (paddr - DRAM_BASE) as usize;
        let s = bus.dram.as_slice();
        let val = u32::from_le_bytes([s[off], s[off + 1], s[off + 2], s[off + 3]]);
        if dc.is_enabled() {
            record_l1d_fast(bus, dc, paddr, false);
        } else {
            bus.cache.record_access(paddr, BusAccessKind::Load);
        }
        return Ok(val);
    }
    bus.read_u32(paddr, BusAccessKind::Load)
        .map_err(map_bus_err_load)
}

#[inline]
fn phys_read_u64(bus: &mut SystemBus, dc: &mut DecodeCache, paddr: u64) -> Result<u64, Exception> {
    if (SIFIVE_TEST_BASE..SIFIVE_TEST_BASE + SIFIVE_TEST_SIZE).contains(&paddr) {
        return if (paddr & 7) != 0 {
            Err(Exception::LoadAddrMisaligned)
        } else {
            Ok(0)
        };
    }
    let dram_end = DRAM_BASE + bus.dram.size() as u64;
    if (paddr & 7) == 0 && paddr >= DRAM_BASE && paddr + 8 <= dram_end {
        let off = (paddr - DRAM_BASE) as usize;
        let s = bus.dram.as_slice();
        let val = u64::from_le_bytes([
            s[off],
            s[off + 1],
            s[off + 2],
            s[off + 3],
            s[off + 4],
            s[off + 5],
            s[off + 6],
            s[off + 7],
        ]);
        if dc.is_enabled() {
            record_l1d_fast(bus, dc, paddr, false);
        } else {
            bus.cache.record_access(paddr, BusAccessKind::Load);
        }
        return Ok(val);
    }
    bus.read_u64(paddr, BusAccessKind::Load)
        .map_err(map_bus_err_load)
}

#[inline]
fn invalidate_reservations(harts: &mut [HartState], paddr: u64, skip_hart: Option<usize>) {
    let granule = paddr & !7;
    for (idx, hart) in harts.iter_mut().enumerate() {
        if Some(idx) == skip_hart {
            continue;
        }
        if let Some(res) = hart.lr_reservation {
            if (res & !7) == granule {
                hart.lr_reservation = None;
            }
        }
    }
}

fn phys_write_u8(
    bus: &mut SystemBus,
    decode_cache: &mut DecodeCache,
    harts: &mut [HartState],
    acting_hart: usize,
    paddr: u64,
    val: u8,
) -> Result<Option<MachineExit>, Exception> {
    if (SIFIVE_TEST_BASE..SIFIVE_TEST_BASE + SIFIVE_TEST_SIZE).contains(&paddr) {
        return Ok(None);
    }
    let dram_end = DRAM_BASE + bus.dram.size() as u64;
    if paddr >= DRAM_BASE && paddr < dram_end {
        bus.dram.as_mut_slice()[(paddr - DRAM_BASE) as usize] = val;
        if decode_cache.is_enabled() {
            record_l1d_fast(bus, decode_cache, paddr, true);
        } else {
            bus.cache.record_access(paddr, BusAccessKind::Store);
        }
    } else {
        bus.write_u8(paddr, val).map_err(map_bus_err_store)?;
    }
    decode_cache.notify_phys_write(paddr, 1);
    if harts.len() > 1 {
        invalidate_reservations(harts, paddr, Some(acting_hart));
    }
    Ok(None)
}

fn phys_write_u16(
    bus: &mut SystemBus,
    decode_cache: &mut DecodeCache,
    harts: &mut [HartState],
    acting_hart: usize,
    paddr: u64,
    val: u16,
) -> Result<Option<MachineExit>, Exception> {
    if (SIFIVE_TEST_BASE..SIFIVE_TEST_BASE + SIFIVE_TEST_SIZE).contains(&paddr) {
        if (paddr & 1) != 0 {
            return Err(Exception::StoreAddrMisaligned);
        }
        if paddr == SIFIVE_TEST_BASE {
            return Ok(decode_sifive_finisher(val as u32));
        }
        return Ok(None);
    }
    let dram_end = DRAM_BASE + bus.dram.size() as u64;
    if (paddr & 1) == 0 && paddr >= DRAM_BASE && paddr + 2 <= dram_end {
        let off = (paddr - DRAM_BASE) as usize;
        bus.dram.as_mut_slice()[off..off + 2].copy_from_slice(&val.to_le_bytes());
        if decode_cache.is_enabled() {
            record_l1d_fast(bus, decode_cache, paddr, true);
        } else {
            bus.cache.record_access(paddr, BusAccessKind::Store);
        }
    } else {
        bus.write_u16(paddr, val).map_err(map_bus_err_store)?;
    }
    decode_cache.notify_phys_write(paddr, 2);
    if harts.len() > 1 {
        invalidate_reservations(harts, paddr, Some(acting_hart));
    }
    Ok(None)
}

fn phys_write_u32(
    bus: &mut SystemBus,
    decode_cache: &mut DecodeCache,
    harts: &mut [HartState],
    acting_hart: usize,
    paddr: u64,
    val: u32,
) -> Result<Option<MachineExit>, Exception> {
    if (SIFIVE_TEST_BASE..SIFIVE_TEST_BASE + SIFIVE_TEST_SIZE).contains(&paddr) {
        if (paddr & 3) != 0 {
            return Err(Exception::StoreAddrMisaligned);
        }
        if paddr == SIFIVE_TEST_BASE {
            return Ok(decode_sifive_finisher(val));
        }
        return Ok(None);
    }
    let dram_end = DRAM_BASE + bus.dram.size() as u64;
    if (paddr & 3) == 0 && paddr >= DRAM_BASE && paddr + 4 <= dram_end {
        let off = (paddr - DRAM_BASE) as usize;
        bus.dram.as_mut_slice()[off..off + 4].copy_from_slice(&val.to_le_bytes());
        if decode_cache.is_enabled() {
            record_l1d_fast(bus, decode_cache, paddr, true);
        } else {
            bus.cache.record_access(paddr, BusAccessKind::Store);
        }
    } else {
        bus.write_u32(paddr, val).map_err(map_bus_err_store)?;
    }
    decode_cache.notify_phys_write(paddr, 4);
    if harts.len() > 1 {
        invalidate_reservations(harts, paddr, Some(acting_hart));
    }
    Ok(None)
}

fn phys_write_u64(
    bus: &mut SystemBus,
    decode_cache: &mut DecodeCache,
    harts: &mut [HartState],
    acting_hart: usize,
    paddr: u64,
    val: u64,
) -> Result<Option<MachineExit>, Exception> {
    if (SIFIVE_TEST_BASE..SIFIVE_TEST_BASE + SIFIVE_TEST_SIZE).contains(&paddr) {
        if (paddr & 7) != 0 {
            return Err(Exception::StoreAddrMisaligned);
        }
        if paddr == SIFIVE_TEST_BASE {
            return Ok(decode_sifive_finisher(val as u32));
        }
        return Ok(None);
    }
    let dram_end = DRAM_BASE + bus.dram.size() as u64;
    if (paddr & 7) == 0 && paddr >= DRAM_BASE && paddr + 8 <= dram_end {
        let off = (paddr - DRAM_BASE) as usize;
        bus.dram.as_mut_slice()[off..off + 8].copy_from_slice(&val.to_le_bytes());
        if decode_cache.is_enabled() {
            record_l1d_fast(bus, decode_cache, paddr, true);
        } else {
            bus.cache.record_access(paddr, BusAccessKind::Store);
        }
    } else {
        bus.write_u64(paddr, val).map_err(map_bus_err_store)?;
    }
    decode_cache.notify_phys_write(paddr, 8);
    if harts.len() > 1 {
        invalidate_reservations(harts, paddr, Some(acting_hart));
    }
    Ok(None)
}

#[inline]
fn is_sv39_active(eff_priv: PrivMode, satp: u64) -> bool {
    eff_priv != PrivMode::Machine && (satp >> SATP_MODE_SHIFT) == SATP_MODE_SV39
}

#[inline]
fn populate_soft_tlb(
    paddr: u64,
    vaddr: u64,
    satp: u64,
    eff_priv: PrivMode,
    mstatus: u64,
    dram_size: usize,
    epoch: u64,
    tlb_gen: u64,
) -> SoftTlbEntry {
    let ppage = paddr & !0xFFF;
    let dram_end = DRAM_BASE + dram_size as u64;
    let is_ram = ppage >= DRAM_BASE && ppage + 0x1000 <= dram_end;
    SoftTlbEntry {
        valid: true,
        satp,
        eff_priv: eff_priv.as_u8(),
        status_perm_bits: mstatus & SOFT_TLB_STATUS_MASK,
        vpage: vaddr & !0xFFF,
        ppage,
        is_ram,
        epoch,
        tlb_gen,
    }
}

#[inline]
fn soft_tlb_matches(
    entry: &SoftTlbEntry,
    vaddr: u64,
    satp: u64,
    eff_priv: PrivMode,
    mstatus: u64,
    epoch: u64,
) -> bool {
    entry.valid
        && entry.vpage == (vaddr & !0xFFF)
        && entry.epoch == epoch
        && entry.satp == satp
        && entry.eff_priv == eff_priv.as_u8()
        && entry.status_perm_bits == (mstatus & SOFT_TLB_STATUS_MASK)
}

/// Fetches and decodes one RV64IMAC instruction at `pc` for `harts[hart_id]`, consulting `uITLB`
/// and [`DecodeCache`] when enabled while maintaining bit-exact L1-I/L2/TLB profiling statistics.
fn fetch_and_decode(
    hart_id: usize,
    harts: &mut [HartState],
    bus: &mut SystemBus,
    decode_cache: &mut DecodeCache,
) -> Result<DecodedInstr, (Exception, u64)> {
    let pc = harts[hart_id].pc;
    if (pc & 1) != 0 {
        return Err((Exception::InstructionAddrMisaligned, pc));
    }

    let priv_mode = harts[hart_id].priv_mode;
    let mstatus = harts[hart_id].csrs.mstatus;
    let satp = harts[hart_id].csrs.satp;
    let dc_enabled = decode_cache.is_enabled();

    // 1. Ultra-fast intra-block cursor path (stays within the same 4 KiB physical page).
    if dc_enabled {
        if let Some(cur) = harts[hart_id].block_cursor {
            if cur.expected_pc == pc {
                if let Some((decoded, has_more)) = decode_cache.try_step_cursor(
                    cur.slot,
                    cur.block_start_paddr,
                    cur.instr_idx,
                    cur.global_epoch,
                    cur.page_epoch,
                    cur.current_paddr,
                ) {
                    if is_sv39_active(priv_mode, satp) {
                        record_tlb_on_soft_hit_step(bus, decode_cache, pc, satp);
                    }
                    record_l1i_tracked(bus, decode_cache, cur.current_paddr);
                    harts[hart_id].block_cursor = if has_more && !decoded.op.is_terminator() {
                        Some(BlockCursor {
                            slot: cur.slot,
                            block_start_paddr: cur.block_start_paddr,
                            expected_pc: pc.wrapping_add(decoded.len as u64),
                            current_paddr: cur.current_paddr + decoded.len as u64,
                            instr_idx: cur.instr_idx + 1,
                            global_epoch: cur.global_epoch,
                            page_epoch: cur.page_epoch,
                        })
                    } else {
                        None
                    };
                    return Ok(decoded);
                }
            }
            harts[hart_id].block_cursor = None;
        }
    }

    // 2. Single-page fast path (`(pc & 0xFFF) <= 0xFFC`).
    if (pc & 0xFFF) <= 0xFFC {
        let paddr = if dc_enabled
            && soft_tlb_matches(
                &harts[hart_id].uitlb,
                pc,
                satp,
                priv_mode,
                mstatus,
                decode_cache.fetch_epoch(),
            ) {
            if is_sv39_active(priv_mode, satp) {
                record_tlb_on_soft_hit_step(bus, decode_cache, pc, satp);
            }
            harts[hart_id].uitlb.ppage | (pc & 0xFFF)
        } else {
            let (pa, was_tlb_miss) = translate_vaddr_with_pt_track(
                bus,
                pc,
                MmuAccessKind::Fetch,
                priv_mode,
                mstatus,
                satp,
                if dc_enabled {
                    Some(&mut decode_cache.pt_pages)
                } else {
                    None
                },
            )
            .map_err(|e| (e, pc))?;
            if dc_enabled {
                if was_tlb_miss {
                    decode_cache.bump_tlb_gen();
                }
                harts[hart_id].uitlb = populate_soft_tlb(
                    pa,
                    pc,
                    satp,
                    priv_mode,
                    mstatus,
                    bus.dram.size(),
                    decode_cache.fetch_epoch(),
                    decode_cache.hw_tlb_gen,
                );
            }
            pa
        };

        let dram_end = DRAM_BASE + bus.dram.size() as u64;
        if paddr >= DRAM_BASE && paddr + 4 <= dram_end {
            if dc_enabled {
                record_l1i_tracked(bus, decode_cache, paddr);
                match decode_cache.fetch_or_build(&bus.dram, paddr) {
                    Ok((slot, first, block_len, g_epoch, p_epoch)) => {
                        if block_len > 1 && !first.op.is_terminator() {
                            harts[hart_id].block_cursor = Some(BlockCursor {
                                slot,
                                block_start_paddr: paddr,
                                expected_pc: pc.wrapping_add(first.len as u64),
                                current_paddr: paddr + first.len as u64,
                                instr_idx: 1,
                                global_epoch: g_epoch,
                                page_epoch: p_epoch,
                            });
                        }
                        return Ok(first);
                    }
                    Err(exc) => return Err((exc, fault_tval_for_fetch(exc, pc))),
                }
            } else {
                let raw32 = bus
                    .read_u32(paddr, BusAccessKind::Fetch)
                    .map_err(|_| (Exception::InstructionAccessFault, pc))?;
                return decode(&raw32.to_le_bytes())
                    .map_err(|exc| (exc, fault_tval_for_fetch(exc, pc)));
            }
        }
    }

    // 3. Cross-page (`(pc & 0xFFF) == 0xFFE`), DRAM-tail, or MMIO fetch path via 16-bit parcels.
    let (paddr_lo, miss_lo) = translate_vaddr_with_pt_track(
        bus,
        pc,
        MmuAccessKind::Fetch,
        priv_mode,
        mstatus,
        satp,
        if dc_enabled {
            Some(&mut decode_cache.pt_pages)
        } else {
            None
        },
    )
    .map_err(|e| (e, pc))?;
    if dc_enabled && miss_lo {
        decode_cache.bump_tlb_gen();
    }
    let lo16 = bus
        .read_u16(paddr_lo, BusAccessKind::Fetch)
        .map_err(|_| (Exception::InstructionAccessFault, pc))?;

    if (lo16 & 0b11) != 0b11 {
        return decode(&lo16.to_le_bytes()).map_err(|exc| (exc, fault_tval_for_fetch(exc, pc)));
    }

    let pc_hi = pc.wrapping_add(2);
    let (paddr_hi, miss_hi) = translate_vaddr_with_pt_track(
        bus,
        pc_hi,
        MmuAccessKind::Fetch,
        priv_mode,
        mstatus,
        satp,
        if dc_enabled {
            Some(&mut decode_cache.pt_pages)
        } else {
            None
        },
    )
    .map_err(|e| (e, pc_hi))?;
    if dc_enabled && miss_hi {
        decode_cache.bump_tlb_gen();
    }
    let hi16 = bus
        .read_u16(paddr_hi, BusAccessKind::Fetch)
        .map_err(|_| (Exception::InstructionAccessFault, pc_hi))?;
    let raw32 = (lo16 as u32) | ((hi16 as u32) << 16);
    decode(&raw32.to_le_bytes()).map_err(|exc| (exc, fault_tval_for_fetch(exc, pc)))
}

#[inline]
fn record_trap_into_hart(
    cycle: u64,
    hart: &mut HartState,
    trap: Trap,
    epc: u64,
    tval: u64,
) -> TrapRecord {
    let target_priv = hart.take_trap(trap, epc, tval);
    TrapRecord {
        cycle,
        hart_id: hart.hart_id,
        is_interrupt: trap.is_interrupt(),
        cause_name: trap.name(),
        cause_code: trap.cause_code(),
        epc,
        tval,
        target_priv,
    }
}

/// Coupled `uITLB` + `uDTLB` + `DecodedBlock` burst executor invoked by `Machine::run_steps`
/// when `enable_decode_cache == true`, `breakpoints` is empty, and a single hart is active.
pub(crate) fn try_exec_cached_block(
    hart_id: usize,
    max_burst: u64,
    harts: &mut [HartState],
    bus: &mut SystemBus,
    decode_cache: &mut DecodeCache,
) -> BurstOutcome {
    if max_burst == 0 || !decode_cache.is_enabled() || harts[hart_id].wfi {
        return BurstOutcome::FallbackSingleStep;
    }

    let mut budget = max_burst;
    let mie = harts[hart_id].csrs.mie;
    if mie != 0 {
        let hw_irq = bus.irq_state_for_hart(hart_id);
        let mtime = bus.clint.mtime();
        if harts[hart_id]
            .check_pending_interrupt(hw_irq, mtime, true)
            .is_some()
        {
            return BurstOutcome::FallbackSingleStep;
        }
        if (mie & (MIE_MTIE | MIE_STIE)) != 0 {
            let next_cmp = bus
                .clint
                .mtimecmp_for(hart_id)
                .min(harts[hart_id].csrs.stimecmp);
            if mtime >= next_cmp {
                return BurstOutcome::FallbackSingleStep;
            }
            budget = budget.min(next_cmp - mtime);
        }
    }

    let start_pc = harts[hart_id].pc;
    if (start_pc & 1) != 0 || (start_pc & 0xFFF) > 0xFFC {
        return BurstOutcome::FallbackSingleStep;
    }

    let start_priv = harts[hart_id].priv_mode;
    let mstatus = harts[hart_id].csrs.mstatus;
    let satp = harts[hart_id].csrs.satp;
    let g_epoch = decode_cache.fetch_epoch();

    // Require warm `uITLB` RAM hit (cold page misses populate `uITLB` via `step_hart_once`).
    if !soft_tlb_matches(
        &harts[hart_id].uitlb,
        start_pc,
        satp,
        start_priv,
        mstatus,
        g_epoch,
    ) || !harts[hart_id].uitlb.is_ram
    {
        return BurstOutcome::FallbackSingleStep;
    }

    let start_pa = harts[hart_id].uitlb.ppage | (start_pc & 0xFFF);
    let Ok((slot_idx, block, was_dc_hit)) =
        decode_cache.get_or_build_block_burst(&bus.dram, start_pa)
    else {
        return BurstOutcome::FallbackSingleStep;
    };

    let block_len = block.len as usize;
    if budget < (block_len as u64) {
        return BurstOutcome::FallbackSingleStep;
    }

    let eff_data_priv = effective_data_priv(start_priv, mstatus);
    let sv39_fetch = is_sv39_active(start_priv, satp);
    let sv39_data = is_sv39_active(eff_data_priv, satp);

    let mut cur_pc = start_pc;
    let mut cur_pa = start_pa;
    let mut last_pc = start_pc;
    let mut last_mem: Option<(u64, bool)> = None;
    let mut retired = 0usize;

    for idx in 0..block_len {
        let dec = block.instrs[idx];
        let step_len = dec.len as u64;
        let mut next_pc = cur_pc.wrapping_add(step_len);

        match dec.op {
            Instr::Addi { rd, rs1, imm } => {
                let v = harts[hart_id].read_gpr(rs1).wrapping_add(imm as u64);
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Add { rd, rs1, rs2 } => {
                let v = harts[hart_id]
                    .read_gpr(rs1)
                    .wrapping_add(harts[hart_id].read_gpr(rs2));
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Sub { rd, rs1, rs2 } => {
                let v = harts[hart_id]
                    .read_gpr(rs1)
                    .wrapping_sub(harts[hart_id].read_gpr(rs2));
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Xor { rd, rs1, rs2 } => {
                let v = harts[hart_id].read_gpr(rs1) ^ harts[hart_id].read_gpr(rs2);
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Or { rd, rs1, rs2 } => {
                let v = harts[hart_id].read_gpr(rs1) | harts[hart_id].read_gpr(rs2);
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::And { rd, rs1, rs2 } => {
                let v = harts[hart_id].read_gpr(rs1) & harts[hart_id].read_gpr(rs2);
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Slli { rd, rs1, shamt } => {
                let v = harts[hart_id].read_gpr(rs1) << (shamt & 0x3F);
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Srli { rd, rs1, shamt } => {
                let v = harts[hart_id].read_gpr(rs1) >> (shamt & 0x3F);
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Srai { rd, rs1, shamt } => {
                let v = ((harts[hart_id].read_gpr(rs1) as i64) >> (shamt & 0x3F)) as u64;
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Xori { rd, rs1, imm } => {
                let v = harts[hart_id].read_gpr(rs1) ^ (imm as u64);
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Ori { rd, rs1, imm } => {
                let v = harts[hart_id].read_gpr(rs1) | (imm as u64);
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Andi { rd, rs1, imm } => {
                let v = harts[hart_id].read_gpr(rs1) & (imm as u64);
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Slti { rd, rs1, imm } => {
                let v = ((harts[hart_id].read_gpr(rs1) as i64) < imm) as u64;
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Sltiu { rd, rs1, imm } => {
                let v = (harts[hart_id].read_gpr(rs1) < (imm as u64)) as u64;
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Slt { rd, rs1, rs2 } => {
                let v = ((harts[hart_id].read_gpr(rs1) as i64)
                    < (harts[hart_id].read_gpr(rs2) as i64)) as u64;
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Sltu { rd, rs1, rs2 } => {
                let v = (harts[hart_id].read_gpr(rs1) < harts[hart_id].read_gpr(rs2)) as u64;
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Sll { rd, rs1, rs2 } => {
                let sh = (harts[hart_id].read_gpr(rs2) & 0x3F) as u32;
                harts[hart_id].write_gpr(rd, harts[hart_id].read_gpr(rs1) << sh);
            }
            Instr::Srl { rd, rs1, rs2 } => {
                let sh = (harts[hart_id].read_gpr(rs2) & 0x3F) as u32;
                harts[hart_id].write_gpr(rd, harts[hart_id].read_gpr(rs1) >> sh);
            }
            Instr::Sra { rd, rs1, rs2 } => {
                let sh = (harts[hart_id].read_gpr(rs2) & 0x3F) as u32;
                let v = ((harts[hart_id].read_gpr(rs1) as i64) >> sh) as u64;
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Lui { rd, imm } => {
                harts[hart_id].write_gpr(rd, imm as u64);
            }
            Instr::Auipc { rd, imm } => {
                harts[hart_id].write_gpr(rd, cur_pc.wrapping_add(imm as u64));
            }
            Instr::Addiw { rd, rs1, imm } => {
                let sum32 = (harts[hart_id].read_gpr(rs1) as u32).wrapping_add(imm as u32);
                harts[hart_id].write_gpr(rd, (sum32 as i32 as i64) as u64);
            }
            Instr::Slliw { rd, rs1, shamt } => {
                let res32 = (harts[hart_id].read_gpr(rs1) as u32) << (shamt & 0x1F);
                harts[hart_id].write_gpr(rd, (res32 as i32 as i64) as u64);
            }
            Instr::Srliw { rd, rs1, shamt } => {
                let res32 = (harts[hart_id].read_gpr(rs1) as u32) >> (shamt & 0x1F);
                harts[hart_id].write_gpr(rd, (res32 as i32 as i64) as u64);
            }
            Instr::Sraiw { rd, rs1, shamt } => {
                let res32 = (harts[hart_id].read_gpr(rs1) as i32) >> (shamt & 0x1F);
                harts[hart_id].write_gpr(rd, (res32 as i64) as u64);
            }
            Instr::Addw { rd, rs1, rs2 } => {
                let sum32 = (harts[hart_id].read_gpr(rs1) as u32)
                    .wrapping_add(harts[hart_id].read_gpr(rs2) as u32);
                harts[hart_id].write_gpr(rd, (sum32 as i32 as i64) as u64);
            }
            Instr::Subw { rd, rs1, rs2 } => {
                let diff32 = (harts[hart_id].read_gpr(rs1) as u32)
                    .wrapping_sub(harts[hart_id].read_gpr(rs2) as u32);
                harts[hart_id].write_gpr(rd, (diff32 as i32 as i64) as u64);
            }
            Instr::Sllw { rd, rs1, rs2 } => {
                let sh = (harts[hart_id].read_gpr(rs2) & 0x1F) as u32;
                let res32 = (harts[hart_id].read_gpr(rs1) as u32) << sh;
                harts[hart_id].write_gpr(rd, (res32 as i32 as i64) as u64);
            }
            Instr::Srlw { rd, rs1, rs2 } => {
                let sh = (harts[hart_id].read_gpr(rs2) & 0x1F) as u32;
                let res32 = (harts[hart_id].read_gpr(rs1) as u32) >> sh;
                harts[hart_id].write_gpr(rd, (res32 as i32 as i64) as u64);
            }
            Instr::Sraw { rd, rs1, rs2 } => {
                let sh = (harts[hart_id].read_gpr(rs2) & 0x1F) as u32;
                let res32 = (harts[hart_id].read_gpr(rs1) as i32) >> sh;
                harts[hart_id].write_gpr(rd, (res32 as i64) as u64);
            }
            Instr::Mul { rd, rs1, rs2 } => {
                let v = harts[hart_id]
                    .read_gpr(rs1)
                    .wrapping_mul(harts[hart_id].read_gpr(rs2));
                harts[hart_id].write_gpr(rd, v);
            }
            Instr::Mulw { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1) as i32;
                let b = harts[hart_id].read_gpr(rs2) as i32;
                harts[hart_id].write_gpr(rd, (a.wrapping_mul(b) as i64) as u64);
            }

            // Fast-path RAM Loads via `uDTLB`
            Instr::Ld { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                if (vaddr & 7) != 0
                    || !soft_tlb_matches(
                        &harts[hart_id].udtlb_r,
                        vaddr,
                        satp,
                        eff_data_priv,
                        mstatus,
                        g_epoch,
                    )
                    || !harts[hart_id].udtlb_r.is_ram
                {
                    break;
                }
                if sv39_data {
                    record_tlb_on_soft_hit_burst(
                        bus,
                        decode_cache,
                        &mut harts[hart_id].udtlb_r,
                        vaddr,
                        satp,
                    );
                }
                let paddr = harts[hart_id].udtlb_r.ppage | (vaddr & 0xFFF);
                let off = (paddr - DRAM_BASE) as usize;
                let s = bus.dram.as_slice();
                let val = u64::from_le_bytes([
                    s[off],
                    s[off + 1],
                    s[off + 2],
                    s[off + 3],
                    s[off + 4],
                    s[off + 5],
                    s[off + 6],
                    s[off + 7],
                ]);
                record_l1d_fast(bus, decode_cache, paddr, false);
                harts[hart_id].write_gpr(rd, val);
                last_mem = Some((paddr, false));
            }
            Instr::Lw { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                if (vaddr & 3) != 0
                    || !soft_tlb_matches(
                        &harts[hart_id].udtlb_r,
                        vaddr,
                        satp,
                        eff_data_priv,
                        mstatus,
                        g_epoch,
                    )
                    || !harts[hart_id].udtlb_r.is_ram
                {
                    break;
                }
                if sv39_data {
                    record_tlb_on_soft_hit_burst(
                        bus,
                        decode_cache,
                        &mut harts[hart_id].udtlb_r,
                        vaddr,
                        satp,
                    );
                }
                let paddr = harts[hart_id].udtlb_r.ppage | (vaddr & 0xFFF);
                let off = (paddr - DRAM_BASE) as usize;
                let s = bus.dram.as_slice();
                let val = u32::from_le_bytes([s[off], s[off + 1], s[off + 2], s[off + 3]]);
                record_l1d_fast(bus, decode_cache, paddr, false);
                harts[hart_id].write_gpr(rd, (val as i32 as i64) as u64);
                last_mem = Some((paddr, false));
            }
            Instr::Lwu { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                if (vaddr & 3) != 0
                    || !soft_tlb_matches(
                        &harts[hart_id].udtlb_r,
                        vaddr,
                        satp,
                        eff_data_priv,
                        mstatus,
                        g_epoch,
                    )
                    || !harts[hart_id].udtlb_r.is_ram
                {
                    break;
                }
                if sv39_data {
                    record_tlb_on_soft_hit_burst(
                        bus,
                        decode_cache,
                        &mut harts[hart_id].udtlb_r,
                        vaddr,
                        satp,
                    );
                }
                let paddr = harts[hart_id].udtlb_r.ppage | (vaddr & 0xFFF);
                let off = (paddr - DRAM_BASE) as usize;
                let s = bus.dram.as_slice();
                let val = u32::from_le_bytes([s[off], s[off + 1], s[off + 2], s[off + 3]]);
                record_l1d_fast(bus, decode_cache, paddr, false);
                harts[hart_id].write_gpr(rd, val as u64);
                last_mem = Some((paddr, false));
            }
            Instr::Lbu { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                if !soft_tlb_matches(
                    &harts[hart_id].udtlb_r,
                    vaddr,
                    satp,
                    eff_data_priv,
                    mstatus,
                    g_epoch,
                ) || !harts[hart_id].udtlb_r.is_ram
                {
                    break;
                }
                if sv39_data {
                    record_tlb_on_soft_hit_burst(
                        bus,
                        decode_cache,
                        &mut harts[hart_id].udtlb_r,
                        vaddr,
                        satp,
                    );
                }
                let paddr = harts[hart_id].udtlb_r.ppage | (vaddr & 0xFFF);
                let val = bus.dram.as_slice()[(paddr - DRAM_BASE) as usize];
                record_l1d_fast(bus, decode_cache, paddr, false);
                harts[hart_id].write_gpr(rd, val as u64);
                last_mem = Some((paddr, false));
            }

            // Fast-path RAM Stores via `uDTLB` (only to pure data pages, never code or PTE pages!)
            Instr::Sd { rs1, rs2, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                if (vaddr & 7) != 0
                    || !soft_tlb_matches(
                        &harts[hart_id].udtlb_w,
                        vaddr,
                        satp,
                        eff_data_priv,
                        mstatus,
                        g_epoch,
                    )
                    || !harts[hart_id].udtlb_w.is_ram
                {
                    break;
                }
                let paddr = harts[hart_id].udtlb_w.ppage | (vaddr & 0xFFF);
                if decode_cache.is_special_phys_page(paddr) {
                    break;
                }
                if sv39_data {
                    record_tlb_on_soft_hit_burst(
                        bus,
                        decode_cache,
                        &mut harts[hart_id].udtlb_w,
                        vaddr,
                        satp,
                    );
                }
                let val = harts[hart_id].read_gpr(rs2);
                let off = (paddr - DRAM_BASE) as usize;
                bus.dram.as_mut_slice()[off..off + 8].copy_from_slice(&val.to_le_bytes());
                record_l1d_fast(bus, decode_cache, paddr, true);
                if harts.len() > 1 {
                    invalidate_reservations(harts, paddr, Some(hart_id));
                }
                last_mem = Some((paddr, true));
            }
            Instr::Sw { rs1, rs2, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                if (vaddr & 3) != 0
                    || !soft_tlb_matches(
                        &harts[hart_id].udtlb_w,
                        vaddr,
                        satp,
                        eff_data_priv,
                        mstatus,
                        g_epoch,
                    )
                    || !harts[hart_id].udtlb_w.is_ram
                {
                    break;
                }
                let paddr = harts[hart_id].udtlb_w.ppage | (vaddr & 0xFFF);
                if decode_cache.is_special_phys_page(paddr) {
                    break;
                }
                if sv39_data {
                    record_tlb_on_soft_hit_burst(
                        bus,
                        decode_cache,
                        &mut harts[hart_id].udtlb_w,
                        vaddr,
                        satp,
                    );
                }
                let val = harts[hart_id].read_gpr(rs2) as u32;
                let off = (paddr - DRAM_BASE) as usize;
                bus.dram.as_mut_slice()[off..off + 4].copy_from_slice(&val.to_le_bytes());
                record_l1d_fast(bus, decode_cache, paddr, true);
                if harts.len() > 1 {
                    invalidate_reservations(harts, paddr, Some(hart_id));
                }
                last_mem = Some((paddr, true));
            }

            // Terminal Branches & Jumps
            Instr::Beq { rs1, rs2, offset } => {
                if harts[hart_id].read_gpr(rs1) == harts[hart_id].read_gpr(rs2) {
                    next_pc = cur_pc.wrapping_add(offset as u64);
                }
            }
            Instr::Bne { rs1, rs2, offset } => {
                if harts[hart_id].read_gpr(rs1) != harts[hart_id].read_gpr(rs2) {
                    next_pc = cur_pc.wrapping_add(offset as u64);
                }
            }
            Instr::Blt { rs1, rs2, offset } => {
                if (harts[hart_id].read_gpr(rs1) as i64) < (harts[hart_id].read_gpr(rs2) as i64) {
                    next_pc = cur_pc.wrapping_add(offset as u64);
                }
            }
            Instr::Bge { rs1, rs2, offset } => {
                if (harts[hart_id].read_gpr(rs1) as i64) >= (harts[hart_id].read_gpr(rs2) as i64) {
                    next_pc = cur_pc.wrapping_add(offset as u64);
                }
            }
            Instr::Bltu { rs1, rs2, offset } => {
                if harts[hart_id].read_gpr(rs1) < harts[hart_id].read_gpr(rs2) {
                    next_pc = cur_pc.wrapping_add(offset as u64);
                }
            }
            Instr::Bgeu { rs1, rs2, offset } => {
                if harts[hart_id].read_gpr(rs1) >= harts[hart_id].read_gpr(rs2) {
                    next_pc = cur_pc.wrapping_add(offset as u64);
                }
            }
            Instr::Jal { rd, offset } => {
                let target = cur_pc.wrapping_add(offset as u64);
                harts[hart_id].write_gpr(rd, cur_pc.wrapping_add(step_len));
                next_pc = target;
            }
            Instr::Jalr { rd, rs1, offset } => {
                let base = harts[hart_id].read_gpr(rs1);
                let target = base.wrapping_add(offset as u64) & !1;
                harts[hart_id].write_gpr(rd, cur_pc.wrapping_add(step_len));
                next_pc = target;
            }
            Instr::Fence => {}

            // Delegate CSR, SBI/Ecall, Ebreak, Mret/Sret, Wfi, SfenceVma, FenceI, Atomics & rare loads/stores
            _ => break,
        }

        last_pc = cur_pc;
        cur_pc = next_pc;
        cur_pa += step_len;
        retired += 1;
    }

    if retired == 0 {
        if !was_dc_hit {
            // Block was just built on a miss; `step_hart_once` will hit it immediately, so adjust
            // stats (`misses += 1`, `hits` compensated by -1? No: count `misses += 1` now and let
            // `step_hart_once` hit!). Even simpler: only record stats below when `retired >= 1`;
            // if `retired == 0` on a newly built block, record the 1 miss and clear slot? No: keep
            // slot valid and don't double-count — `get_or_build_block_burst` didn't touch hits/misses!
            decode_cache.stats.misses += 1;
            decode_cache.stats.hits = decode_cache.stats.hits.wrapping_sub(0);
            // Set cursor or let `fetch_or_build` hit? `fetch_or_build` would increment `hits += 1`,
            // so total for instr 0 would be `1 miss + 1 hit` unless we invalidate slot!
            // Invalidating the slot when `retired == 0 && !was_dc_hit` keeps exact `1 miss, 0 hits`!
            decode_cache.invalidate_all();
            decode_cache.stats.invalidations -= 1;
            decode_cache.stats.misses -= 1;
            decode_cache.stats.blocks_built -= 1;
        }
        return BurstOutcome::FallbackSingleStep;
    }

    let retired_u64 = retired as u64;
    if was_dc_hit {
        decode_cache.stats.hits += retired_u64;
    } else {
        decode_cache.stats.misses += 1;
        decode_cache.stats.hits += retired_u64 - 1;
    }

    // Batch ITLB accounting (all `retired` instructions lie on the exact same 4 KiB page)
    if sv39_fetch {
        if harts[hart_id].uitlb.tlb_gen == decode_cache.hw_tlb_gen {
            bus.cache.tlb.stats.accesses += retired_u64;
            bus.cache.tlb.stats.hits += retired_u64;
        } else {
            record_tlb_on_soft_hit_burst(
                bus,
                decode_cache,
                &mut harts[hart_id].uitlb,
                start_pc,
                satp,
            );
            if retired_u64 > 1 {
                bus.cache.tlb.stats.accesses += retired_u64 - 1;
                bus.cache.tlb.stats.hits += retired_u64 - 1;
            }
        }
    }

    // Batch L1-I accounting
    if block.verified_l1i_gen == decode_cache.l1i_gen && bus.cache.l1i.config.line_bytes == 64 {
        bus.cache.l1i.stats.accesses += retired_u64;
        bus.cache.l1i.stats.hits += retired_u64;
    } else {
        let mut pa = start_pa;
        let mut all_hit = true;
        for k in 0..retired {
            if !record_l1i_tracked(bus, decode_cache, pa) {
                all_hit = false;
            }
            pa += block.instrs[k].len as u64;
        }
        if all_hit && retired == block_len {
            decode_cache.mark_block_l1i_verified(slot_idx, start_pa, decode_cache.l1i_gen);
        }
    }

    harts[hart_id].pc = cur_pc;
    harts[hart_id].priv_cycles[start_priv as usize] =
        harts[hart_id].priv_cycles[start_priv as usize].wrapping_add(retired_u64);
    harts[hart_id].csrs.mcycle = harts[hart_id].csrs.mcycle.wrapping_add(retired_u64);
    harts[hart_id].csrs.minstret = harts[hart_id].csrs.minstret.wrapping_add(retired_u64);

    harts[hart_id].block_cursor = if retired < block_len {
        Some(BlockCursor {
            slot: slot_idx,
            block_start_paddr: start_pa,
            expected_pc: cur_pc,
            current_paddr: cur_pa,
            instr_idx: retired as u8,
            global_epoch: block.global_epoch,
            page_epoch: block.page_epoch,
        })
    } else {
        None
    };

    BurstOutcome::Retired {
        count: retired_u64,
        last_pc,
        next_pc: cur_pc,
        priv_mode: start_priv,
        last_decoded: block.instrs[retired - 1],
        last_mem,
    }
}

/// Steps `harts[hart_id]` by one cycle.
pub fn step_hart_once(
    cycle: u64,
    hart_id: usize,
    harts: &mut [HartState],
    bus: &mut SystemBus,
    decode_cache: &mut DecodeCache,
    config: &MachineConfig,
) -> HartStepOutcome {
    let clint_mtime = bus.clint.mtime();

    // 1. Check asynchronous interrupts (fast skip when `mie == 0`).
    if harts[hart_id].csrs.mie != 0 {
        let hw_irq = bus.irq_state_for_hart(hart_id);
        if let Some(intr) =
            harts[hart_id].check_pending_interrupt(hw_irq, clint_mtime, config.enable_sbi)
        {
            let start_pc = harts[hart_id].pc;
            let start_priv = harts[hart_id].priv_mode;
            harts[hart_id].record_cycle();
            let rec = record_trap_into_hart(
                cycle,
                &mut harts[hart_id],
                Trap::Interrupt(intr),
                start_pc,
                0,
            );
            return HartStepOutcome::Stepped {
                trace: StepTrace {
                    hart_id,
                    pc: start_pc,
                    next_pc: harts[hart_id].pc,
                    priv_mode: start_priv,
                    decoded: None,
                    mem_paddr: None,
                    mem_is_write: false,
                    trap: Some(rec),
                    is_call: false,
                    is_ret: false,
                    syscall_no: None,
                },
                exit: None,
            };
        }
    }

    // If still asleep in `WFI`, consume idle cycle without retiring an instruction.
    if harts[hart_id].wfi {
        harts[hart_id].record_cycle();
        return HartStepOutcome::IdleWfi;
    }

    let start_pc = harts[hart_id].pc;
    let start_priv = harts[hart_id].priv_mode;
    harts[hart_id].record_cycle();

    // 2. Fetch & Decode
    let decoded = match fetch_and_decode(hart_id, harts, bus, decode_cache) {
        Ok(d) => d,
        Err((exc, tval)) => {
            let rec = record_trap_into_hart(
                cycle,
                &mut harts[hart_id],
                Trap::Exception(exc),
                start_pc,
                tval,
            );
            return HartStepOutcome::Stepped {
                trace: StepTrace {
                    hart_id,
                    pc: start_pc,
                    next_pc: harts[hart_id].pc,
                    priv_mode: start_priv,
                    decoded: None,
                    mem_paddr: None,
                    mem_is_write: false,
                    trap: Some(rec),
                    is_call: false,
                    is_ret: false,
                    syscall_no: None,
                },
                exit: None,
            };
        }
    };

    let step_len = decoded.len as u64;
    let mut next_pc = start_pc.wrapping_add(step_len);
    let mut mem_paddr: Option<u64> = None;
    let mut mem_is_write = false;
    let mut is_call = false;
    let mut is_ret = false;
    let mut syscall_no: Option<u64> = None;
    let mut pending_exit: Option<MachineExit> = None;

    let exec_res: Result<(), (Exception, u64)> = (|| {
        match decoded.op {
            // ================================================================
            // Upper Immediate (`imm` is PRE-SHIFTED in `simcore-isa`!)
            // ================================================================
            Instr::Lui { rd, imm } => {
                harts[hart_id].write_gpr(rd, imm as u64);
            }
            Instr::Auipc { rd, imm } => {
                harts[hart_id].write_gpr(rd, start_pc.wrapping_add(imm as u64));
            }

            // ================================================================
            // Unconditional Jumps & RAS Call/Ret Hints
            // ================================================================
            Instr::Jal { rd, offset } => {
                let target = start_pc.wrapping_add(offset as u64);
                harts[hart_id].write_gpr(rd, start_pc.wrapping_add(step_len));
                next_pc = target;
                is_call = rd == 1 || rd == 5;
            }
            Instr::Jalr { rd, rs1, offset } => {
                let base = harts[hart_id].read_gpr(rs1);
                let target = base.wrapping_add(offset as u64) & !1;
                harts[hart_id].write_gpr(rd, start_pc.wrapping_add(step_len));
                next_pc = target;

                let rd_link = rd == 1 || rd == 5;
                let rs1_link = rs1 == 1 || rs1 == 5;
                if !rd_link && rs1_link {
                    is_ret = true;
                } else if rd_link && !rs1_link {
                    is_call = true;
                } else if rd_link && rs1_link {
                    is_call = true;
                    if rd != rs1 {
                        is_ret = true;
                    }
                }
            }

            // ================================================================
            // Conditional Branches
            // ================================================================
            Instr::Beq { rs1, rs2, offset } => {
                if harts[hart_id].read_gpr(rs1) == harts[hart_id].read_gpr(rs2) {
                    next_pc = start_pc.wrapping_add(offset as u64);
                }
            }
            Instr::Bne { rs1, rs2, offset } => {
                if harts[hart_id].read_gpr(rs1) != harts[hart_id].read_gpr(rs2) {
                    next_pc = start_pc.wrapping_add(offset as u64);
                }
            }
            Instr::Blt { rs1, rs2, offset } => {
                if (harts[hart_id].read_gpr(rs1) as i64) < (harts[hart_id].read_gpr(rs2) as i64) {
                    next_pc = start_pc.wrapping_add(offset as u64);
                }
            }
            Instr::Bge { rs1, rs2, offset } => {
                if (harts[hart_id].read_gpr(rs1) as i64) >= (harts[hart_id].read_gpr(rs2) as i64) {
                    next_pc = start_pc.wrapping_add(offset as u64);
                }
            }
            Instr::Bltu { rs1, rs2, offset } => {
                if harts[hart_id].read_gpr(rs1) < harts[hart_id].read_gpr(rs2) {
                    next_pc = start_pc.wrapping_add(offset as u64);
                }
            }
            Instr::Bgeu { rs1, rs2, offset } => {
                if harts[hart_id].read_gpr(rs1) >= harts[hart_id].read_gpr(rs2) {
                    next_pc = start_pc.wrapping_add(offset as u64);
                }
            }

            // ================================================================
            // Loads
            // ================================================================
            Instr::Lb { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let paddr = translate_load(&mut harts[hart_id], bus, decode_cache, vaddr, 1)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u8(bus, decode_cache, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, (val as i8 as i64) as u64);
            }
            Instr::Lbu { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let paddr = translate_load(&mut harts[hart_id], bus, decode_cache, vaddr, 1)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u8(bus, decode_cache, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, val as u64);
            }
            Instr::Lh { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let paddr = translate_load(&mut harts[hart_id], bus, decode_cache, vaddr, 2)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u16(bus, decode_cache, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, (val as i16 as i64) as u64);
            }
            Instr::Lhu { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let paddr = translate_load(&mut harts[hart_id], bus, decode_cache, vaddr, 2)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u16(bus, decode_cache, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, val as u64);
            }
            Instr::Lw { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let paddr = translate_load(&mut harts[hart_id], bus, decode_cache, vaddr, 4)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u32(bus, decode_cache, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, (val as i32 as i64) as u64);
            }
            Instr::Lwu { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let paddr = translate_load(&mut harts[hart_id], bus, decode_cache, vaddr, 4)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u32(bus, decode_cache, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, val as u64);
            }
            Instr::Ld { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let paddr = translate_load(&mut harts[hart_id], bus, decode_cache, vaddr, 8)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u64(bus, decode_cache, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, val);
            }

            // ================================================================
            // Stores
            // ================================================================
            Instr::Sb { rs1, rs2, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let val = harts[hart_id].read_gpr(rs2) as u8;
                let paddr = translate_store(&mut harts[hart_id], bus, decode_cache, vaddr, 1)?;
                mem_paddr = Some(paddr);
                mem_is_write = true;
                pending_exit = phys_write_u8(bus, decode_cache, harts, hart_id, paddr, val)
                    .map_err(|e| (e, vaddr))?;
            }
            Instr::Sh { rs1, rs2, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let val = harts[hart_id].read_gpr(rs2) as u16;
                let paddr = translate_store(&mut harts[hart_id], bus, decode_cache, vaddr, 2)?;
                mem_paddr = Some(paddr);
                mem_is_write = true;
                pending_exit = phys_write_u16(bus, decode_cache, harts, hart_id, paddr, val)
                    .map_err(|e| (e, vaddr))?;
            }
            Instr::Sw { rs1, rs2, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let val = harts[hart_id].read_gpr(rs2) as u32;
                let paddr = translate_store(&mut harts[hart_id], bus, decode_cache, vaddr, 4)?;
                mem_paddr = Some(paddr);
                mem_is_write = true;
                pending_exit = phys_write_u32(bus, decode_cache, harts, hart_id, paddr, val)
                    .map_err(|e| (e, vaddr))?;
            }
            Instr::Sd { rs1, rs2, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let val = harts[hart_id].read_gpr(rs2);
                let paddr = translate_store(&mut harts[hart_id], bus, decode_cache, vaddr, 8)?;
                mem_paddr = Some(paddr);
                mem_is_write = true;
                pending_exit = phys_write_u64(bus, decode_cache, harts, hart_id, paddr, val)
                    .map_err(|e| (e, vaddr))?;
            }

            // ================================================================
            // RV64I Immediate ALU & 32-bit Word Immediate ALU
            // ================================================================
            Instr::Addi { rd, rs1, imm } => {
                let res = harts[hart_id].read_gpr(rs1).wrapping_add(imm as u64);
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Slti { rd, rs1, imm } => {
                let res = ((harts[hart_id].read_gpr(rs1) as i64) < imm) as u64;
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Sltiu { rd, rs1, imm } => {
                let res = (harts[hart_id].read_gpr(rs1) < (imm as u64)) as u64;
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Xori { rd, rs1, imm } => {
                let res = harts[hart_id].read_gpr(rs1) ^ (imm as u64);
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Ori { rd, rs1, imm } => {
                let res = harts[hart_id].read_gpr(rs1) | (imm as u64);
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Andi { rd, rs1, imm } => {
                let res = harts[hart_id].read_gpr(rs1) & (imm as u64);
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Slli { rd, rs1, shamt } => {
                let res = harts[hart_id].read_gpr(rs1) << (shamt & 0x3F);
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Srli { rd, rs1, shamt } => {
                let res = harts[hart_id].read_gpr(rs1) >> (shamt & 0x3F);
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Srai { rd, rs1, shamt } => {
                let res = ((harts[hart_id].read_gpr(rs1) as i64) >> (shamt & 0x3F)) as u64;
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Addiw { rd, rs1, imm } => {
                let sum32 = (harts[hart_id].read_gpr(rs1) as u32).wrapping_add(imm as u32);
                harts[hart_id].write_gpr(rd, (sum32 as i32 as i64) as u64);
            }
            Instr::Slliw { rd, rs1, shamt } => {
                let res32 = (harts[hart_id].read_gpr(rs1) as u32) << (shamt & 0x1F);
                harts[hart_id].write_gpr(rd, (res32 as i32 as i64) as u64);
            }
            Instr::Srliw { rd, rs1, shamt } => {
                let res32 = (harts[hart_id].read_gpr(rs1) as u32) >> (shamt & 0x1F);
                harts[hart_id].write_gpr(rd, (res32 as i32 as i64) as u64);
            }
            Instr::Sraiw { rd, rs1, shamt } => {
                let res32 = (harts[hart_id].read_gpr(rs1) as i32) >> (shamt & 0x1F);
                harts[hart_id].write_gpr(rd, (res32 as i64) as u64);
            }

            // ================================================================
            // RV64I Register-Register ALU & 32-bit Word ALU
            // ================================================================
            Instr::Add { rd, rs1, rs2 } => {
                let res = harts[hart_id]
                    .read_gpr(rs1)
                    .wrapping_add(harts[hart_id].read_gpr(rs2));
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Sub { rd, rs1, rs2 } => {
                let res = harts[hart_id]
                    .read_gpr(rs1)
                    .wrapping_sub(harts[hart_id].read_gpr(rs2));
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Sll { rd, rs1, rs2 } => {
                let sh = (harts[hart_id].read_gpr(rs2) & 0x3F) as u32;
                harts[hart_id].write_gpr(rd, harts[hart_id].read_gpr(rs1) << sh);
            }
            Instr::Slt { rd, rs1, rs2 } => {
                let res = ((harts[hart_id].read_gpr(rs1) as i64)
                    < (harts[hart_id].read_gpr(rs2) as i64)) as u64;
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Sltu { rd, rs1, rs2 } => {
                let res = (harts[hart_id].read_gpr(rs1) < harts[hart_id].read_gpr(rs2)) as u64;
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Xor { rd, rs1, rs2 } => {
                let res = harts[hart_id].read_gpr(rs1) ^ harts[hart_id].read_gpr(rs2);
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Srl { rd, rs1, rs2 } => {
                let sh = (harts[hart_id].read_gpr(rs2) & 0x3F) as u32;
                harts[hart_id].write_gpr(rd, harts[hart_id].read_gpr(rs1) >> sh);
            }
            Instr::Sra { rd, rs1, rs2 } => {
                let sh = (harts[hart_id].read_gpr(rs2) & 0x3F) as u32;
                let res = ((harts[hart_id].read_gpr(rs1) as i64) >> sh) as u64;
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Or { rd, rs1, rs2 } => {
                let res = harts[hart_id].read_gpr(rs1) | harts[hart_id].read_gpr(rs2);
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::And { rd, rs1, rs2 } => {
                let res = harts[hart_id].read_gpr(rs1) & harts[hart_id].read_gpr(rs2);
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Addw { rd, rs1, rs2 } => {
                let sum32 = (harts[hart_id].read_gpr(rs1) as u32)
                    .wrapping_add(harts[hart_id].read_gpr(rs2) as u32);
                harts[hart_id].write_gpr(rd, (sum32 as i32 as i64) as u64);
            }
            Instr::Subw { rd, rs1, rs2 } => {
                let diff32 = (harts[hart_id].read_gpr(rs1) as u32)
                    .wrapping_sub(harts[hart_id].read_gpr(rs2) as u32);
                harts[hart_id].write_gpr(rd, (diff32 as i32 as i64) as u64);
            }
            Instr::Sllw { rd, rs1, rs2 } => {
                let sh = (harts[hart_id].read_gpr(rs2) & 0x1F) as u32;
                let res32 = (harts[hart_id].read_gpr(rs1) as u32) << sh;
                harts[hart_id].write_gpr(rd, (res32 as i32 as i64) as u64);
            }
            Instr::Srlw { rd, rs1, rs2 } => {
                let sh = (harts[hart_id].read_gpr(rs2) & 0x1F) as u32;
                let res32 = (harts[hart_id].read_gpr(rs1) as u32) >> sh;
                harts[hart_id].write_gpr(rd, (res32 as i32 as i64) as u64);
            }
            Instr::Sraw { rd, rs1, rs2 } => {
                let sh = (harts[hart_id].read_gpr(rs2) & 0x1F) as u32;
                let res32 = (harts[hart_id].read_gpr(rs1) as i32) >> sh;
                harts[hart_id].write_gpr(rd, (res32 as i64) as u64);
            }

            // ================================================================
            // RV64M Integer Multiplication & Division (Full Spec Edge Cases)
            // ================================================================
            Instr::Mul { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1);
                let b = harts[hart_id].read_gpr(rs2);
                harts[hart_id].write_gpr(rd, a.wrapping_mul(b));
            }
            Instr::Mulh { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1) as i64 as i128;
                let b = harts[hart_id].read_gpr(rs2) as i64 as i128;
                harts[hart_id].write_gpr(rd, ((a.wrapping_mul(b)) >> 64) as u64);
            }
            Instr::Mulhsu { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1) as i64 as i128;
                let b = harts[hart_id].read_gpr(rs2) as u128 as i128;
                harts[hart_id].write_gpr(rd, ((a.wrapping_mul(b)) >> 64) as u64);
            }
            Instr::Mulhu { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1) as u128;
                let b = harts[hart_id].read_gpr(rs2) as u128;
                harts[hart_id].write_gpr(rd, ((a * b) >> 64) as u64);
            }
            Instr::Div { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1) as i64;
                let b = harts[hart_id].read_gpr(rs2) as i64;
                let res = if b == 0 {
                    u64::MAX
                } else if a == i64::MIN && b == -1 {
                    i64::MIN as u64
                } else {
                    a.wrapping_div(b) as u64
                };
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Divu { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1);
                let b = harts[hart_id].read_gpr(rs2);
                let res = if b == 0 { u64::MAX } else { a / b };
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Rem { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1) as i64;
                let b = harts[hart_id].read_gpr(rs2) as i64;
                let res = if b == 0 {
                    a as u64
                } else if a == i64::MIN && b == -1 {
                    0
                } else {
                    a.wrapping_rem(b) as u64
                };
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Remu { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1);
                let b = harts[hart_id].read_gpr(rs2);
                let res = if b == 0 { a } else { a % b };
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Mulw { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1) as i32;
                let b = harts[hart_id].read_gpr(rs2) as i32;
                harts[hart_id].write_gpr(rd, (a.wrapping_mul(b) as i64) as u64);
            }
            Instr::Divw { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1) as i32;
                let b = harts[hart_id].read_gpr(rs2) as i32;
                let res = if b == 0 {
                    u64::MAX
                } else if a == i32::MIN && b == -1 {
                    (i32::MIN as i64) as u64
                } else {
                    (a.wrapping_div(b) as i64) as u64
                };
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Divuw { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1) as u32;
                let b = harts[hart_id].read_gpr(rs2) as u32;
                let res = if b == 0 {
                    u64::MAX
                } else {
                    ((a / b) as i32 as i64) as u64
                };
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Remw { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1) as i32;
                let b = harts[hart_id].read_gpr(rs2) as i32;
                let res = if b == 0 {
                    (a as i64) as u64
                } else if a == i32::MIN && b == -1 {
                    0
                } else {
                    (a.wrapping_rem(b) as i64) as u64
                };
                harts[hart_id].write_gpr(rd, res);
            }
            Instr::Remuw { rd, rs1, rs2 } => {
                let a = harts[hart_id].read_gpr(rs1) as u32;
                let b = harts[hart_id].read_gpr(rs2) as u32;
                let res = if b == 0 {
                    (a as i32 as i64) as u64
                } else {
                    ((a % b) as i32 as i64) as u64
                };
                harts[hart_id].write_gpr(rd, res);
            }

            // ================================================================
            // RV64A Atomics: LR / SC & All 18 Word/Doubleword AMO Operations
            // ================================================================
            Instr::LrW { rd, rs1, .. } => {
                let vaddr = harts[hart_id].read_gpr(rs1);
                let paddr = translate_load(&mut harts[hart_id], bus, decode_cache, vaddr, 4)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u32(bus, decode_cache, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].lr_reservation = Some(paddr);
                harts[hart_id].write_gpr(rd, (val as i32 as i64) as u64);
            }
            Instr::ScW { rd, rs1, rs2, .. } => {
                let vaddr = harts[hart_id].read_gpr(rs1);
                let store_val = harts[hart_id].read_gpr(rs2) as u32;
                let paddr = translate_store(&mut harts[hart_id], bus, decode_cache, vaddr, 4)?;
                mem_paddr = Some(paddr);
                let matched = harts[hart_id].lr_reservation == Some(paddr);
                harts[hart_id].lr_reservation = None;
                if matched {
                    mem_is_write = true;
                    pending_exit =
                        phys_write_u32(bus, decode_cache, harts, hart_id, paddr, store_val)
                            .map_err(|e| (e, vaddr))?;
                    harts[hart_id].write_gpr(rd, 0);
                } else {
                    harts[hart_id].write_gpr(rd, 1);
                }
            }
            Instr::LrD { rd, rs1, .. } => {
                let vaddr = harts[hart_id].read_gpr(rs1);
                let paddr = translate_load(&mut harts[hart_id], bus, decode_cache, vaddr, 8)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u64(bus, decode_cache, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].lr_reservation = Some(paddr);
                harts[hart_id].write_gpr(rd, val);
            }
            Instr::ScD { rd, rs1, rs2, .. } => {
                let vaddr = harts[hart_id].read_gpr(rs1);
                let store_val = harts[hart_id].read_gpr(rs2);
                let paddr = translate_store(&mut harts[hart_id], bus, decode_cache, vaddr, 8)?;
                mem_paddr = Some(paddr);
                let matched = harts[hart_id].lr_reservation == Some(paddr);
                harts[hart_id].lr_reservation = None;
                if matched {
                    mem_is_write = true;
                    pending_exit =
                        phys_write_u64(bus, decode_cache, harts, hart_id, paddr, store_val)
                            .map_err(|e| (e, vaddr))?;
                    harts[hart_id].write_gpr(rd, 0);
                } else {
                    harts[hart_id].write_gpr(rd, 1);
                }
            }

            Instr::AmoswapW { rd, rs1, rs2, .. }
            | Instr::AmoaddW { rd, rs1, rs2, .. }
            | Instr::AmoxorW { rd, rs1, rs2, .. }
            | Instr::AmoandW { rd, rs1, rs2, .. }
            | Instr::AmoorW { rd, rs1, rs2, .. }
            | Instr::AmominW { rd, rs1, rs2, .. }
            | Instr::AmomaxW { rd, rs1, rs2, .. }
            | Instr::AmominuW { rd, rs1, rs2, .. }
            | Instr::AmomaxuW { rd, rs1, rs2, .. } => {
                let vaddr = harts[hart_id].read_gpr(rs1);
                let rhs = harts[hart_id].read_gpr(rs2) as u32;
                let paddr = translate_store(&mut harts[hart_id], bus, decode_cache, vaddr, 4)?;
                mem_paddr = Some(paddr);
                mem_is_write = true;
                let old = phys_read_u32(bus, decode_cache, paddr).map_err(|e| {
                    let store_exc = match e {
                        Exception::LoadAddrMisaligned => Exception::StoreAddrMisaligned,
                        _ => Exception::StoreAccessFault,
                    };
                    (store_exc, vaddr)
                })?;
                let new_val = match decoded.op {
                    Instr::AmoswapW { .. } => rhs,
                    Instr::AmoaddW { .. } => old.wrapping_add(rhs),
                    Instr::AmoxorW { .. } => old ^ rhs,
                    Instr::AmoandW { .. } => old & rhs,
                    Instr::AmoorW { .. } => old | rhs,
                    Instr::AmominW { .. } => ((old as i32).min(rhs as i32)) as u32,
                    Instr::AmomaxW { .. } => ((old as i32).max(rhs as i32)) as u32,
                    Instr::AmominuW { .. } => old.min(rhs),
                    Instr::AmomaxuW { .. } => old.max(rhs),
                    _ => unreachable!(),
                };
                pending_exit = phys_write_u32(bus, decode_cache, harts, hart_id, paddr, new_val)
                    .map_err(|e| (e, vaddr))?;
                invalidate_reservations(harts, paddr, None);
                harts[hart_id].write_gpr(rd, (old as i32 as i64) as u64);
            }

            Instr::AmoswapD { rd, rs1, rs2, .. }
            | Instr::AmoaddD { rd, rs1, rs2, .. }
            | Instr::AmoxorD { rd, rs1, rs2, .. }
            | Instr::AmoandD { rd, rs1, rs2, .. }
            | Instr::AmoorD { rd, rs1, rs2, .. }
            | Instr::AmominD { rd, rs1, rs2, .. }
            | Instr::AmomaxD { rd, rs1, rs2, .. }
            | Instr::AmominuD { rd, rs1, rs2, .. }
            | Instr::AmomaxuD { rd, rs1, rs2, .. } => {
                let vaddr = harts[hart_id].read_gpr(rs1);
                let rhs = harts[hart_id].read_gpr(rs2);
                let paddr = translate_store(&mut harts[hart_id], bus, decode_cache, vaddr, 8)?;
                mem_paddr = Some(paddr);
                mem_is_write = true;
                let old = phys_read_u64(bus, decode_cache, paddr).map_err(|e| {
                    let store_exc = match e {
                        Exception::LoadAddrMisaligned => Exception::StoreAddrMisaligned,
                        _ => Exception::StoreAccessFault,
                    };
                    (store_exc, vaddr)
                })?;
                let new_val = match decoded.op {
                    Instr::AmoswapD { .. } => rhs,
                    Instr::AmoaddD { .. } => old.wrapping_add(rhs),
                    Instr::AmoxorD { .. } => old ^ rhs,
                    Instr::AmoandD { .. } => old & rhs,
                    Instr::AmoorD { .. } => old | rhs,
                    Instr::AmominD { .. } => ((old as i64).min(rhs as i64)) as u64,
                    Instr::AmomaxD { .. } => ((old as i64).max(rhs as i64)) as u64,
                    Instr::AmominuD { .. } => old.min(rhs),
                    Instr::AmomaxuD { .. } => old.max(rhs),
                    _ => unreachable!(),
                };
                pending_exit = phys_write_u64(bus, decode_cache, harts, hart_id, paddr, new_val)
                    .map_err(|e| (e, vaddr))?;
                invalidate_reservations(harts, paddr, None);
                harts[hart_id].write_gpr(rd, old);
            }

            // ================================================================
            // Zicsr Instructions
            // ================================================================
            Instr::Csrrw { rd, rs1, csr } => {
                let hw_irq = bus.irq_state_for_hart(hart_id);
                let src = harts[hart_id].read_gpr(rs1);
                let cur_priv = harts[hart_id].priv_mode;
                let old = harts[hart_id]
                    .csrs
                    .read_checked(
                        csr,
                        cur_priv,
                        true,
                        decoded.raw,
                        hw_irq,
                        clint_mtime,
                        config.enable_sbi,
                    )
                    .map_err(|e| (e, decoded.raw as u64))?;
                let satp_changed = harts[hart_id].csrs.write_unchecked(csr, src, clint_mtime);
                if satp_changed || matches!(csr, CSR_SATP | CSR_MSTATUS | CSR_SSTATUS) {
                    harts[hart_id].flush_soft_tlb();
                }
                harts[hart_id].write_gpr(rd, old);
            }
            Instr::Csrrs { rd, rs1, csr } => {
                let hw_irq = bus.irq_state_for_hart(hart_id);
                let src = harts[hart_id].read_gpr(rs1);
                let do_write = rs1 != 0;
                let cur_priv = harts[hart_id].priv_mode;
                let old = harts[hart_id]
                    .csrs
                    .read_checked(
                        csr,
                        cur_priv,
                        do_write,
                        decoded.raw,
                        hw_irq,
                        clint_mtime,
                        config.enable_sbi,
                    )
                    .map_err(|e| (e, decoded.raw as u64))?;
                if do_write {
                    let satp_changed =
                        harts[hart_id]
                            .csrs
                            .write_unchecked(csr, old | src, clint_mtime);
                    if satp_changed || matches!(csr, CSR_SATP | CSR_MSTATUS | CSR_SSTATUS) {
                        harts[hart_id].flush_soft_tlb();
                    }
                }
                harts[hart_id].write_gpr(rd, old);
            }
            Instr::Csrrc { rd, rs1, csr } => {
                let hw_irq = bus.irq_state_for_hart(hart_id);
                let src = harts[hart_id].read_gpr(rs1);
                let do_write = rs1 != 0;
                let cur_priv = harts[hart_id].priv_mode;
                let old = harts[hart_id]
                    .csrs
                    .read_checked(
                        csr,
                        cur_priv,
                        do_write,
                        decoded.raw,
                        hw_irq,
                        clint_mtime,
                        config.enable_sbi,
                    )
                    .map_err(|e| (e, decoded.raw as u64))?;
                if do_write {
                    let satp_changed =
                        harts[hart_id]
                            .csrs
                            .write_unchecked(csr, old & !src, clint_mtime);
                    if satp_changed || matches!(csr, CSR_SATP | CSR_MSTATUS | CSR_SSTATUS) {
                        harts[hart_id].flush_soft_tlb();
                    }
                }
                harts[hart_id].write_gpr(rd, old);
            }
            Instr::Csrrwi { rd, zimm, csr } => {
                let hw_irq = bus.irq_state_for_hart(hart_id);
                let src = (zimm & 0x1F) as u64;
                let cur_priv = harts[hart_id].priv_mode;
                let old = harts[hart_id]
                    .csrs
                    .read_checked(
                        csr,
                        cur_priv,
                        true,
                        decoded.raw,
                        hw_irq,
                        clint_mtime,
                        config.enable_sbi,
                    )
                    .map_err(|e| (e, decoded.raw as u64))?;
                let satp_changed = harts[hart_id].csrs.write_unchecked(csr, src, clint_mtime);
                if satp_changed || matches!(csr, CSR_SATP | CSR_MSTATUS | CSR_SSTATUS) {
                    harts[hart_id].flush_soft_tlb();
                }
                harts[hart_id].write_gpr(rd, old);
            }
            Instr::Csrrsi { rd, zimm, csr } => {
                let hw_irq = bus.irq_state_for_hart(hart_id);
                let src = (zimm & 0x1F) as u64;
                let do_write = src != 0;
                let cur_priv = harts[hart_id].priv_mode;
                let old = harts[hart_id]
                    .csrs
                    .read_checked(
                        csr,
                        cur_priv,
                        do_write,
                        decoded.raw,
                        hw_irq,
                        clint_mtime,
                        config.enable_sbi,
                    )
                    .map_err(|e| (e, decoded.raw as u64))?;
                if do_write {
                    let satp_changed =
                        harts[hart_id]
                            .csrs
                            .write_unchecked(csr, old | src, clint_mtime);
                    if satp_changed || matches!(csr, CSR_SATP | CSR_MSTATUS | CSR_SSTATUS) {
                        harts[hart_id].flush_soft_tlb();
                    }
                }
                harts[hart_id].write_gpr(rd, old);
            }
            Instr::Csrrci { rd, zimm, csr } => {
                let hw_irq = bus.irq_state_for_hart(hart_id);
                let src = (zimm & 0x1F) as u64;
                let do_write = src != 0;
                let cur_priv = harts[hart_id].priv_mode;
                let old = harts[hart_id]
                    .csrs
                    .read_checked(
                        csr,
                        cur_priv,
                        do_write,
                        decoded.raw,
                        hw_irq,
                        clint_mtime,
                        config.enable_sbi,
                    )
                    .map_err(|e| (e, decoded.raw as u64))?;
                if do_write {
                    let satp_changed =
                        harts[hart_id]
                            .csrs
                            .write_unchecked(csr, old & !src, clint_mtime);
                    if satp_changed || matches!(csr, CSR_SATP | CSR_MSTATUS | CSR_SSTATUS) {
                        harts[hart_id].flush_soft_tlb();
                    }
                }
                harts[hart_id].write_gpr(rd, old);
            }

            // ================================================================
            // Fences, System & Privileged Instructions
            // ================================================================
            Instr::Fence => {}
            Instr::FenceI => {
                bus.cache.flush_icache();
                decode_cache.invalidate_all();
                for h in harts.iter_mut() {
                    h.flush_soft_tlb();
                }
            }
            Instr::SfenceVma { rs1, rs2 } => {
                let cur_priv = harts[hart_id].priv_mode;
                if cur_priv == PrivMode::User
                    || (cur_priv == PrivMode::Supervisor
                        && (harts[hart_id].csrs.mstatus & STATUS_TVM) != 0)
                {
                    return Err((
                        Exception::IllegalInstruction(decoded.raw),
                        decoded.raw as u64,
                    ));
                }
                let vpn_opt = if rs1 == 0 {
                    None
                } else {
                    Some((harts[hart_id].read_gpr(rs1) >> 12) & ((1u64 << 27) - 1))
                };
                let asid_opt = if rs2 == 0 {
                    None
                } else {
                    Some((harts[hart_id].read_gpr(rs2) & 0xFFFF) as u16)
                };
                if vpn_opt.is_none() && asid_opt.is_none() {
                    bus.cache.flush_tlb();
                } else {
                    bus.cache.tlb.flush_selective(vpn_opt, asid_opt);
                }
                decode_cache.invalidate_all();
                for h in harts.iter_mut() {
                    h.flush_soft_tlb();
                }
            }
            Instr::Wfi => {
                let cur_priv = harts[hart_id].priv_mode;
                if cur_priv == PrivMode::User
                    || (cur_priv == PrivMode::Supervisor
                        && (harts[hart_id].csrs.mstatus & STATUS_TW) != 0)
                {
                    return Err((
                        Exception::IllegalInstruction(decoded.raw),
                        decoded.raw as u64,
                    ));
                }
                harts[hart_id].wfi = true;
                harts[hart_id].block_cursor = None;
            }
            Instr::Mret => {
                next_pc = harts[hart_id]
                    .exec_mret(decoded.raw)
                    .map_err(|e| (e, decoded.raw as u64))?;
            }
            Instr::Sret => {
                next_pc = harts[hart_id]
                    .exec_sret(decoded.raw)
                    .map_err(|e| (e, decoded.raw as u64))?;
            }
            Instr::Ebreak => {
                let target_priv =
                    harts[hart_id].trap_target_priv(Trap::Exception(Exception::Breakpoint));
                let handler_tvec = harts[hart_id].tvec_for(target_priv) & !0b11;
                if config.halt_on_ebreak
                    || (config.halt_on_unhandled_ebreak && handler_tvec == 0)
                {
                    pending_exit = Some(MachineExit::Ebreak {
                        hart_id,
                        exit_code: harts[hart_id].read_gpr(10),
                    });
                    next_pc = start_pc;
                } else {
                    return Err((Exception::Breakpoint, start_pc));
                }
            }
            Instr::Ecall => {
                let a7 = harts[hart_id].read_gpr(17);
                syscall_no = Some(a7);
                match start_priv {
                    PrivMode::User => {
                        return Err((Exception::EnvCallFromU, 0));
                    }
                    PrivMode::Supervisor => {
                        let delegated = (harts[hart_id].csrs.medeleg & (1u64 << 9)) != 0;
                        let mtvec_zero = (harts[hart_id].csrs.mtvec & !0b11) == 0;
                        let should_try_sbi = config.enable_sbi
                            && !delegated
                            && ((mtvec_zero && is_supported_sbi_eid(a7))
                                || is_modern_sbi_eid(a7));
                        if should_try_sbi {
                            match handle_sbi_ecall(hart_id, harts, bus, decode_cache) {
                                SbiOutcome::Handled { exit } => {
                                    pending_exit = exit;
                                }
                                SbiOutcome::NotHandled => {
                                    return Err((Exception::EnvCallFromS, 0));
                                }
                            }
                        } else {
                            return Err((Exception::EnvCallFromS, 0));
                        }
                    }
                    PrivMode::Machine => {
                        let mtvec_zero = (harts[hart_id].csrs.mtvec & !0b11) == 0;
                        if config.enable_sbi && mtvec_zero && is_supported_sbi_eid(a7) {
                            match handle_sbi_ecall(hart_id, harts, bus, decode_cache) {
                                SbiOutcome::Handled { exit } => {
                                    pending_exit = exit;
                                }
                                SbiOutcome::NotHandled => {
                                    return Err((Exception::EnvCallFromM, 0));
                                }
                            }
                        } else {
                            return Err((Exception::EnvCallFromM, 0));
                        }
                    }
                }
            }
        }
        Ok(())
    })();

    match exec_res {
        Ok(()) => {
            harts[hart_id].pc = next_pc;
            harts[hart_id].csrs.minstret = harts[hart_id].csrs.minstret.wrapping_add(1);
            HartStepOutcome::Stepped {
                trace: StepTrace {
                    hart_id,
                    pc: start_pc,
                    next_pc,
                    priv_mode: start_priv,
                    decoded: Some(decoded),
                    mem_paddr,
                    mem_is_write,
                    trap: None,
                    is_call,
                    is_ret,
                    syscall_no,
                },
                exit: pending_exit,
            }
        }
        Err((exc, tval)) => {
            let rec = record_trap_into_hart(
                cycle,
                &mut harts[hart_id],
                Trap::Exception(exc),
                start_pc,
                tval,
            );
            HartStepOutcome::Stepped {
                trace: StepTrace {
                    hart_id,
                    pc: start_pc,
                    next_pc: harts[hart_id].pc,
                    priv_mode: start_priv,
                    decoded: Some(decoded),
                    mem_paddr: None,
                    mem_is_write: false,
                    trap: Some(rec),
                    is_call: false,
                    is_ret: false,
                    syscall_no,
                },
                exit: None,
            }
        }
    }
}

#[inline]
fn translate_load(
    hart: &mut HartState,
    bus: &mut SystemBus,
    decode_cache: &mut DecodeCache,
    vaddr: u64,
    width: u64,
) -> Result<u64, (Exception, u64)> {
    if (vaddr & (width - 1)) != 0 {
        return Err((Exception::LoadAddrMisaligned, vaddr));
    }
    let eff_priv = effective_data_priv(hart.priv_mode, hart.csrs.mstatus);
    let mstatus = hart.csrs.mstatus;
    let satp = hart.csrs.satp;
    let dc_enabled = decode_cache.is_enabled();

    if dc_enabled
        && soft_tlb_matches(
            &hart.udtlb_r,
            vaddr,
            satp,
            eff_priv,
            mstatus,
            decode_cache.fetch_epoch(),
        )
    {
        if is_sv39_active(eff_priv, satp) {
            record_tlb_on_soft_hit_step(bus, decode_cache, vaddr, satp);
        }
        return Ok(hart.udtlb_r.ppage | (vaddr & 0xFFF));
    }

    let (paddr, was_tlb_miss) = translate_vaddr_with_pt_track(
        bus,
        vaddr,
        MmuAccessKind::Load,
        eff_priv,
        mstatus,
        satp,
        if dc_enabled {
            Some(&mut decode_cache.pt_pages)
        } else {
            None
        },
    )
    .map_err(|e| (e, vaddr))?;

    if dc_enabled {
        if was_tlb_miss {
            decode_cache.bump_tlb_gen();
        }
        hart.udtlb_r = populate_soft_tlb(
            paddr,
            vaddr,
            satp,
            eff_priv,
            mstatus,
            bus.dram.size(),
            decode_cache.fetch_epoch(),
            decode_cache.hw_tlb_gen,
        );
    }
    Ok(paddr)
}

#[inline]
fn translate_store(
    hart: &mut HartState,
    bus: &mut SystemBus,
    decode_cache: &mut DecodeCache,
    vaddr: u64,
    width: u64,
) -> Result<u64, (Exception, u64)> {
    if (vaddr & (width - 1)) != 0 {
        return Err((Exception::StoreAddrMisaligned, vaddr));
    }
    let eff_priv = effective_data_priv(hart.priv_mode, hart.csrs.mstatus);
    let mstatus = hart.csrs.mstatus;
    let satp = hart.csrs.satp;
    let dc_enabled = decode_cache.is_enabled();

    if dc_enabled
        && soft_tlb_matches(
            &hart.udtlb_w,
            vaddr,
            satp,
            eff_priv,
            mstatus,
            decode_cache.fetch_epoch(),
        )
    {
        if is_sv39_active(eff_priv, satp) {
            record_tlb_on_soft_hit_step(bus, decode_cache, vaddr, satp);
        }
        return Ok(hart.udtlb_w.ppage | (vaddr & 0xFFF));
    }

    let (paddr, was_tlb_miss) = translate_vaddr_with_pt_track(
        bus,
        vaddr,
        MmuAccessKind::Store,
        eff_priv,
        mstatus,
        satp,
        if dc_enabled {
            Some(&mut decode_cache.pt_pages)
        } else {
            None
        },
    )
    .map_err(|e| (e, vaddr))?;

    if dc_enabled {
        if was_tlb_miss {
            decode_cache.bump_tlb_gen();
        }
        let entry = populate_soft_tlb(
            paddr,
            vaddr,
            satp,
            eff_priv,
            mstatus,
            bus.dram.size(),
            decode_cache.fetch_epoch(),
            decode_cache.hw_tlb_gen,
        );
        hart.udtlb_w = entry;
        // A writable leaf in Sv39 also satisfies read permissions (`!R && W` is reserved),
        // and `PTE_A | PTE_D` are both now set in DRAM!
        hart.udtlb_r = entry;
    }
    Ok(paddr)
}
