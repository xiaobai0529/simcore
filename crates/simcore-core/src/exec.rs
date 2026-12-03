//! RV64IMAC + RVA22/RVA23 (`Zba`/`Zbb`/`Zicond`) + Zicsr + Zifencei + Privileged Execution Engine (`exec.rs`).
//!
//! Executes guest instructions for SMP Harts with two coupled modes:
//! 1. **Golden Reference Mode (`enable_decode_cache = false`)**: Pure uncached 3-level Sv39
//!    page-table walk + raw instruction decoding on every step for `DiffTest` lockstep verification.
//! 2. **Coupled SoftTLB + Macro-Op Fused Superloop (`enable_decode_cache = true`)**: Per-hart
//!    `uITLB` & read/write `uDTLB` micro-TLBs + zero-copy [`DecodedBlock`](crate::decode_cache::DecodedBlock)
//!    chaining with pre-fused [`FusedOp`] pairs in `run_steps`, maintaining 100% bit-exact
//!    architectural state and `L1-I`/`L1-D`/`L2`/`TLB` profiler stats.

use crate::csr_file::MENVCFG_STCE;
use crate::decode_cache::{DecodeCache, FusedOp, MAX_BLOCK_INSTRS};
use crate::hart::{BlockCursor, HartState, SoftTlbEntry};
use crate::machine::{MachineConfig, StepTrace, TrapRecord};
use crate::mmu::{
    effective_data_priv, extract_vpn_for_satp, pmp_allows_full_4k_page,
    translate_vaddr_with_pt_track, MmuAccessKind,
};
use crate::sbi::{
    handle_sbi_ecall, is_modern_sbi_eid, is_supported_sbi_eid, MachineExit, SbiOutcome,
};
use simcore_hw::{
    check_pmp_access, BusAccessKind, BusError, SystemBus, DRAM_BASE, NS_PER_MTIME_TICK,
    VIRTIO0_BASE, VIRTIO0_SIZE, VIRTIO1_BASE, VIRTIO1_SIZE,
};
use simcore_isa::{
    decode, DecodedInstr, Exception, Instr, PrivMode, Trap, CSR_MIP, CSR_MSTATUS, CSR_SATP,
    CSR_SIP, CSR_SSTATUS, MIE_MEIE, MIE_MTIE, MIE_SEIE, MIE_SSIE, MIE_STIE, SATP_MODE_SHIFT,
    SATP_MODE_SV39, SATP_MODE_SV48, STATUS_MXR, STATUS_SUM, STATUS_TVM, STATUS_TW,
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

#[inline(always)]
const fn r_gpr(regs: &[u64; 32], idx: u8) -> u64 {
    if idx == 0 {
        0
    } else {
        regs[(idx as usize) & 31]
    }
}

#[inline(always)]
fn w_gpr(regs: &mut [u64; 32], idx: u8, val: u64) {
    if idx != 0 {
        regs[(idx as usize) & 31] = val;
    }
}

/// Evaluates any of the 34 ratified RVA22/RVA23 (`Zba` + `Zbb` + `Zicond`) integer instructions,
/// returning `Some((rd, result))` or `None` if `op` belongs to another extension.
#[inline(always)]
pub fn eval_rva23_op(op: Instr, regs: &[u64; 32]) -> Option<(u8, u64)> {
    match op {
        // ---- Zba (8): Address Generation ----
        Instr::AddUw { rd, rs1, rs2 } => Some((
            rd,
            (r_gpr(regs, rs1) as u32 as u64).wrapping_add(r_gpr(regs, rs2)),
        )),
        Instr::Sh1add { rd, rs1, rs2 } => {
            Some((rd, (r_gpr(regs, rs1) << 1).wrapping_add(r_gpr(regs, rs2))))
        }
        Instr::Sh1addUw { rd, rs1, rs2 } => Some((
            rd,
            ((r_gpr(regs, rs1) as u32 as u64) << 1).wrapping_add(r_gpr(regs, rs2)),
        )),
        Instr::Sh2add { rd, rs1, rs2 } => {
            Some((rd, (r_gpr(regs, rs1) << 2).wrapping_add(r_gpr(regs, rs2))))
        }
        Instr::Sh2addUw { rd, rs1, rs2 } => Some((
            rd,
            ((r_gpr(regs, rs1) as u32 as u64) << 2).wrapping_add(r_gpr(regs, rs2)),
        )),
        Instr::Sh3add { rd, rs1, rs2 } => {
            Some((rd, (r_gpr(regs, rs1) << 3).wrapping_add(r_gpr(regs, rs2))))
        }
        Instr::Sh3addUw { rd, rs1, rs2 } => Some((
            rd,
            ((r_gpr(regs, rs1) as u32 as u64) << 3).wrapping_add(r_gpr(regs, rs2)),
        )),
        Instr::SlliUw { rd, rs1, shamt } => {
            Some((rd, (r_gpr(regs, rs1) as u32 as u64) << (shamt & 0x3F)))
        }

        // ---- Zbb (24): Basic Bit-Manipulation ----
        Instr::Andn { rd, rs1, rs2 } => Some((rd, r_gpr(regs, rs1) & !r_gpr(regs, rs2))),
        Instr::Orn { rd, rs1, rs2 } => Some((rd, r_gpr(regs, rs1) | !r_gpr(regs, rs2))),
        Instr::Xnor { rd, rs1, rs2 } => Some((rd, !(r_gpr(regs, rs1) ^ r_gpr(regs, rs2)))),
        Instr::Clz { rd, rs1 } => Some((rd, r_gpr(regs, rs1).leading_zeros() as u64)),
        Instr::Clzw { rd, rs1 } => Some((rd, (r_gpr(regs, rs1) as u32).leading_zeros() as u64)),
        Instr::Ctz { rd, rs1 } => Some((rd, r_gpr(regs, rs1).trailing_zeros() as u64)),
        Instr::Ctzw { rd, rs1 } => Some((rd, (r_gpr(regs, rs1) as u32).trailing_zeros() as u64)),
        Instr::Cpop { rd, rs1 } => Some((rd, r_gpr(regs, rs1).count_ones() as u64)),
        Instr::Cpopw { rd, rs1 } => Some((rd, (r_gpr(regs, rs1) as u32).count_ones() as u64)),
        Instr::Max { rd, rs1, rs2 } => Some((
            rd,
            ((r_gpr(regs, rs1) as i64).max(r_gpr(regs, rs2) as i64)) as u64,
        )),
        Instr::Maxu { rd, rs1, rs2 } => Some((rd, r_gpr(regs, rs1).max(r_gpr(regs, rs2)))),
        Instr::Min { rd, rs1, rs2 } => Some((
            rd,
            ((r_gpr(regs, rs1) as i64).min(r_gpr(regs, rs2) as i64)) as u64,
        )),
        Instr::Minu { rd, rs1, rs2 } => Some((rd, r_gpr(regs, rs1).min(r_gpr(regs, rs2)))),
        Instr::SextB { rd, rs1 } => Some((rd, (r_gpr(regs, rs1) as u8 as i8 as i64) as u64)),
        Instr::SextH { rd, rs1 } => Some((rd, (r_gpr(regs, rs1) as u16 as i16 as i64) as u64)),
        Instr::ZextH { rd, rs1 } => Some((rd, (r_gpr(regs, rs1) as u16) as u64)),
        Instr::Rol { rd, rs1, rs2 } => {
            let sh = (r_gpr(regs, rs2) & 0x3F) as u32;
            Some((rd, r_gpr(regs, rs1).rotate_left(sh)))
        }
        Instr::Rolw { rd, rs1, rs2 } => {
            let sh = (r_gpr(regs, rs2) & 0x1F) as u32;
            let r32 = (r_gpr(regs, rs1) as u32).rotate_left(sh);
            Some((rd, (r32 as i32 as i64) as u64))
        }
        Instr::Ror { rd, rs1, rs2 } => {
            let sh = (r_gpr(regs, rs2) & 0x3F) as u32;
            Some((rd, r_gpr(regs, rs1).rotate_right(sh)))
        }
        Instr::Rori { rd, rs1, shamt } => {
            Some((rd, r_gpr(regs, rs1).rotate_right((shamt & 0x3F) as u32)))
        }
        Instr::Roriw { rd, rs1, shamt } => {
            let r32 = (r_gpr(regs, rs1) as u32).rotate_right((shamt & 0x1F) as u32);
            Some((rd, (r32 as i32 as i64) as u64))
        }
        Instr::Rorw { rd, rs1, rs2 } => {
            let sh = (r_gpr(regs, rs2) & 0x1F) as u32;
            let r32 = (r_gpr(regs, rs1) as u32).rotate_right(sh);
            Some((rd, (r32 as i32 as i64) as u64))
        }
        Instr::OrcB { rd, rs1 } => {
            let b = r_gpr(regs, rs1).to_le_bytes();
            let out = [
                if b[0] != 0 { 0xFF } else { 0 },
                if b[1] != 0 { 0xFF } else { 0 },
                if b[2] != 0 { 0xFF } else { 0 },
                if b[3] != 0 { 0xFF } else { 0 },
                if b[4] != 0 { 0xFF } else { 0 },
                if b[5] != 0 { 0xFF } else { 0 },
                if b[6] != 0 { 0xFF } else { 0 },
                if b[7] != 0 { 0xFF } else { 0 },
            ];
            Some((rd, u64::from_le_bytes(out)))
        }
        Instr::Rev8 { rd, rs1 } => Some((rd, r_gpr(regs, rs1).swap_bytes())),

        // ---- Zbs (8): Single-Bit Manipulation ----
        Instr::Bclr { rd, rs1, rs2 } => {
            let bit = (r_gpr(regs, rs2) & 63) as u32;
            Some((rd, r_gpr(regs, rs1) & !(1u64 << bit)))
        }
        Instr::Bclri { rd, rs1, shamt } => {
            let bit = (shamt & 63) as u32;
            Some((rd, r_gpr(regs, rs1) & !(1u64 << bit)))
        }
        Instr::Bext { rd, rs1, rs2 } => {
            let bit = (r_gpr(regs, rs2) & 63) as u32;
            Some((rd, (r_gpr(regs, rs1) >> bit) & 1))
        }
        Instr::Bexti { rd, rs1, shamt } => {
            let bit = (shamt & 63) as u32;
            Some((rd, (r_gpr(regs, rs1) >> bit) & 1))
        }
        Instr::Binv { rd, rs1, rs2 } => {
            let bit = (r_gpr(regs, rs2) & 63) as u32;
            Some((rd, r_gpr(regs, rs1) ^ (1u64 << bit)))
        }
        Instr::Binvi { rd, rs1, shamt } => {
            let bit = (shamt & 63) as u32;
            Some((rd, r_gpr(regs, rs1) ^ (1u64 << bit)))
        }
        Instr::Bset { rd, rs1, rs2 } => {
            let bit = (r_gpr(regs, rs2) & 63) as u32;
            Some((rd, r_gpr(regs, rs1) | (1u64 << bit)))
        }
        Instr::Bseti { rd, rs1, shamt } => {
            let bit = (shamt & 63) as u32;
            Some((rd, r_gpr(regs, rs1) | (1u64 << bit)))
        }

        // ---- Zicond (2): Integer Conditional Operations ----
        Instr::CzeroEqz { rd, rs1, rs2 } => {
            let v = if r_gpr(regs, rs2) == 0 {
                0
            } else {
                r_gpr(regs, rs1)
            };
            Some((rd, v))
        }
        Instr::CzeroNez { rd, rs1, rs2 } => {
            let v = if r_gpr(regs, rs2) != 0 {
                0
            } else {
                r_gpr(regs, rs1)
            };
            Some((rd, v))
        }

        _ => None,
    }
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
fn fetch_parcel_u16(
    bus: &mut SystemBus,
    dc: &mut DecodeCache,
    paddr: u64,
) -> Result<u16, BusError> {
    let misses_before = bus.cache.l1i.stats.misses;
    let res = bus.read_u16(paddr, BusAccessKind::Fetch);
    if bus.cache.l1i.stats.misses != misses_before {
        dc.bump_l1i_gen();
    }
    res
}

#[inline]
fn invalidate_on_virtio_mmio(
    paddr: u64,
    decode_cache: &mut DecodeCache,
    harts: &mut [HartState],
) {
    if ((VIRTIO0_BASE..VIRTIO0_BASE + VIRTIO0_SIZE).contains(&paddr)
        || (VIRTIO1_BASE..VIRTIO1_BASE + VIRTIO1_SIZE).contains(&paddr))
        && decode_cache.is_enabled()
    {
        decode_cache.invalidate_all();
        for h in harts.iter_mut() {
            h.flush_soft_tlb();
        }
    }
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
    let vpn_full = extract_vpn_for_satp(vaddr, satp);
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
    let vpn_full = extract_vpn_for_satp(vaddr, satp);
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
        invalidate_on_virtio_mmio(paddr, decode_cache, harts);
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
        invalidate_on_virtio_mmio(paddr, decode_cache, harts);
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
        invalidate_on_virtio_mmio(paddr, decode_cache, harts);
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
        invalidate_on_virtio_mmio(paddr, decode_cache, harts);
    }
    decode_cache.notify_phys_write(paddr, 8);
    if harts.len() > 1 {
        invalidate_reservations(harts, paddr, Some(acting_hart));
    }
    Ok(None)
}

#[inline]
fn is_sv39_active(eff_priv: PrivMode, satp: u64) -> bool {
    eff_priv != PrivMode::Machine
        && matches!(satp >> SATP_MODE_SHIFT, SATP_MODE_SV39 | SATP_MODE_SV48)
}

#[inline]
#[allow(clippy::too_many_arguments)]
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
        let pmp_active = harts[hart_id].csrs.pmp_active;
        let (paddr, full_page_pmp_ok) = if dc_enabled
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
            (harts[hart_id].uitlb.ppage | (pc & 0xFFF), true)
        } else {
            let pmp_regs = if pmp_active {
                Some((
                    harts[hart_id].csrs.pmpcfg0,
                    harts[hart_id].csrs.pmpcfg2,
                    &harts[hart_id].csrs.pmpaddr,
                ))
            } else {
                None
            };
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
                pmp_regs,
            )
            .map_err(|e| (e, pc))?;

            let page_ok = !pmp_active
                || pmp_allows_full_4k_page(
                    harts[hart_id].csrs.pmpcfg0,
                    harts[hart_id].csrs.pmpcfg2,
                    &harts[hart_id].csrs.pmpaddr,
                    pa & !0xFFF,
                    priv_mode.as_u8(),
                    BusAccessKind::Fetch,
                );
            if dc_enabled {
                if was_tlb_miss {
                    decode_cache.bump_tlb_gen();
                }
                if page_ok {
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
            }
            (pa, page_ok)
        };

        if !full_page_pmp_ok {
            let cfg0 = harts[hart_id].csrs.pmpcfg0;
            let cfg2 = harts[hart_id].csrs.pmpcfg2;
            let addrs = &harts[hart_id].csrs.pmpaddr;
            if !check_pmp_access(cfg0, cfg2, addrs, paddr, 2, priv_mode.as_u8(), BusAccessKind::Fetch)
            {
                return Err((Exception::InstructionAccessFault, pc));
            }
            let b01 = bus.peek_bytes(paddr, 2);
            let lo16 = u16::from_le_bytes([b01[0], b01[1]]);
            if (lo16 & 0b11) != 0b11 {
                let raw16 = fetch_parcel_u16(bus, decode_cache, paddr)
                    .map_err(|_| (Exception::InstructionAccessFault, pc))?;
                return decode(&raw16.to_le_bytes())
                    .map_err(|exc| (exc, fault_tval_for_fetch(exc, pc)));
            }
            if !check_pmp_access(
                cfg0,
                cfg2,
                addrs,
                paddr + 2,
                2,
                priv_mode.as_u8(),
                BusAccessKind::Fetch,
            ) {
                return Err((Exception::InstructionAccessFault, pc.wrapping_add(2)));
            }
        }

        let dram_end = DRAM_BASE + bus.dram.size() as u64;
        if paddr >= DRAM_BASE && paddr + 4 <= dram_end {
            if dc_enabled {
                record_l1i_tracked(bus, decode_cache, paddr);
                match decode_cache.fetch_or_build(&bus.dram, paddr) {
                    Ok((slot, first, block_len, g_epoch, p_epoch)) => {
                        if full_page_pmp_ok && block_len > 1 && !first.op.is_terminator() {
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
    let pmp_active = harts[hart_id].csrs.pmp_active;
    let pmp_regs_lo = if pmp_active {
        Some((
            harts[hart_id].csrs.pmpcfg0,
            harts[hart_id].csrs.pmpcfg2,
            &harts[hart_id].csrs.pmpaddr,
        ))
    } else {
        None
    };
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
        pmp_regs_lo,
    )
    .map_err(|e| (e, pc))?;
    if dc_enabled && miss_lo {
        decode_cache.bump_tlb_gen();
    }
    if pmp_active
        && !check_pmp_access(
            harts[hart_id].csrs.pmpcfg0,
            harts[hart_id].csrs.pmpcfg2,
            &harts[hart_id].csrs.pmpaddr,
            paddr_lo,
            2,
            priv_mode.as_u8(),
            BusAccessKind::Fetch,
        )
    {
        return Err((Exception::InstructionAccessFault, pc));
    }
    let lo16 = fetch_parcel_u16(bus, decode_cache, paddr_lo)
        .map_err(|_| (Exception::InstructionAccessFault, pc))?;

    if (lo16 & 0b11) != 0b11 {
        return decode(&lo16.to_le_bytes()).map_err(|exc| (exc, fault_tval_for_fetch(exc, pc)));
    }

    let pc_hi = pc.wrapping_add(2);
    let pmp_regs_hi = if pmp_active {
        Some((
            harts[hart_id].csrs.pmpcfg0,
            harts[hart_id].csrs.pmpcfg2,
            &harts[hart_id].csrs.pmpaddr,
        ))
    } else {
        None
    };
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
        pmp_regs_hi,
    )
    .map_err(|e| (e, pc_hi))?;
    if dc_enabled && miss_hi {
        decode_cache.bump_tlb_gen();
    }
    if pmp_active
        && !check_pmp_access(
            harts[hart_id].csrs.pmpcfg0,
            harts[hart_id].csrs.pmpcfg2,
            &harts[hart_id].csrs.pmpaddr,
            paddr_hi,
            2,
            priv_mode.as_u8(),
            BusAccessKind::Fetch,
        )
    {
        return Err((Exception::InstructionAccessFault, pc_hi));
    }
    let hi16 = fetch_parcel_u16(bus, decode_cache, paddr_hi)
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

/// Coupled `uITLB` + `uDTLB` + zero-copy `FusedOp` superloop executor invoked by `Machine::run_steps`
/// when `enable_decode_cache == true`, `breakpoints` is empty, and a single hart is active.
pub(crate) fn try_exec_cached_block(
    hart_id: usize,
    max_burst: u64,
    enable_sbi: bool,
    harts: &mut [HartState],
    bus: &mut SystemBus,
    decode_cache: &mut DecodeCache,
) -> BurstOutcome {
    if max_burst == 0 || !decode_cache.is_enabled() || harts[hart_id].wfi {
        return BurstOutcome::FallbackSingleStep;
    }

    let mut budget = max_burst.min(4096);
    let mie = harts[hart_id].csrs.mie;
    if mie != 0 {
        let hw_irq = bus.irq_state_for_hart(hart_id);
        let mtime = bus.clint.mtime();
        if harts[hart_id]
            .check_pending_interrupt(hw_irq, mtime, enable_sbi)
            .is_some()
        {
            return BurstOutcome::FallbackSingleStep;
        }
        if (mie & (MIE_MTIE | MIE_STIE)) != 0 {
            let sstc_active = (harts[hart_id].csrs.menvcfg & MENVCFG_STCE) != 0
                || harts[hart_id].csrs.sbi_timer_armed;
            let eff_stimecmp = if (mie & MIE_STIE) != 0 && sstc_active {
                harts[hart_id].csrs.stimecmp
            } else {
                u64::MAX
            };
            let sbi_fallback_mtip = (mie & MIE_STIE) != 0
                && enable_sbi
                && !harts[hart_id].csrs.sbi_timer_armed
                && harts[hart_id].csrs.stimecmp == u64::MAX
                && harts[hart_id].csrs.mtvec == 0;
            let eff_mtimecmp = if (mie & MIE_MTIE) != 0 || sbi_fallback_mtip {
                bus.clint.mtimecmp_for(hart_id)
            } else {
                u64::MAX
            };
            let next_cmp = eff_mtimecmp.min(eff_stimecmp);
            if mtime >= next_cmp {
                return BurstOutcome::FallbackSingleStep;
            }
            budget = budget.min(next_cmp - mtime);
        }
        if bus.rtc.alarm_running() && (mie & (MIE_MEIE | MIE_SEIE)) != 0 {
            let now_ns = bus.rtc.now_ns(mtime);
            let alarm_ns = bus.rtc.alarm_ns();
            if now_ns >= alarm_ns {
                return BurstOutcome::FallbackSingleStep;
            }
            let ticks_until_alarm = 1 + (alarm_ns - now_ns - 1) / NS_PER_MTIME_TICK;
            budget = budget.min(ticks_until_alarm);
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

    let uitlb_vpage = start_pc & !0xFFF;
    let uitlb_ppage = harts[hart_id].uitlb.ppage;
    let eff_data_priv = effective_data_priv(start_priv, mstatus);
    let sv39_fetch = is_sv39_active(start_priv, satp);
    let sv39_data = is_sv39_active(eff_data_priv, satp);

    let mut regs = harts[hart_id].gpr;
    let mut cur_pc = start_pc;
    let mut last_pc = start_pc;
    let mut last_decoded: Option<DecodedInstr> = None;
    let mut last_mem: Option<(u64, bool)> = None;
    let mut total_retired = 0u64;
    let mut total_fused_exec = 0u64;
    let mut stop_cursor: Option<BlockCursor> = None;

    'chain: loop {
        if total_retired >= budget
            || (cur_pc & 1) != 0
            || (cur_pc & 0xFFF) > 0xFFC
            || (cur_pc & !0xFFF) != uitlb_vpage
        {
            break 'chain;
        }

        let rem_budget = budget - total_retired;
        let block_start_pa = uitlb_ppage | (cur_pc & 0xFFF);

        let (slot_idx, was_dc_hit) = if let Some(s) = decode_cache.lookup_block_slot(block_start_pa)
        {
            let blen = decode_cache.slots[s].len as u64;
            if rem_budget < blen {
                break 'chain;
            }
            (s, true)
        } else {
            if total_retired > 0 && rem_budget < (MAX_BLOCK_INSTRS as u64) {
                break 'chain;
            }
            let Ok((s, hit)) = decode_cache.ensure_block_slot(&bus.dram, block_start_pa) else {
                break 'chain;
            };
            let blen = decode_cache.slots[s].len as u64;
            if rem_budget < blen {
                if !hit {
                    decode_cache.discard_unretired_new_slot(s);
                }
                break 'chain;
            }
            (s, hit)
        };

        let block_len = decode_cache.slots[slot_idx].len as usize;
        let fused_len = decode_cache.slots[slot_idx].fused_len as usize;
        let mut raw_idx = 0usize;
        let mut cur_pa = block_start_pa;
        let mut block_itlb_preverified = false;
        let block_start_pc = cur_pc;

        for f_idx in 0..fused_len {
            let fop = decode_cache.slots[slot_idx].fused[f_idx];
            match fop {
                FusedOp::LiConst {
                    rd,
                    val,
                    len1,
                    len2,
                } => {
                    w_gpr(&mut regs, rd, val);
                    last_pc = cur_pc.wrapping_add(len1 as u64);
                    let total_b = (len1 + len2) as u64;
                    cur_pc = cur_pc.wrapping_add(total_b);
                    cur_pa += total_b;
                    raw_idx += 2;
                    total_fused_exec += 1;
                }
                FusedOp::AuipcAddi {
                    rd,
                    delta,
                    len1,
                    len2,
                } => {
                    w_gpr(&mut regs, rd, cur_pc.wrapping_add(delta));
                    last_pc = cur_pc.wrapping_add(len1 as u64);
                    let total_b = (len1 + len2) as u64;
                    cur_pc = cur_pc.wrapping_add(total_b);
                    cur_pa += total_b;
                    raw_idx += 2;
                    total_fused_exec += 1;
                }
                FusedOp::ShiftLeftAdd {
                    rd,
                    rs1,
                    rs2,
                    shamt,
                    len1,
                    len2,
                } => {
                    let v = (r_gpr(&regs, rs1) << shamt).wrapping_add(r_gpr(&regs, rs2));
                    w_gpr(&mut regs, rd, v);
                    last_pc = cur_pc.wrapping_add(len1 as u64);
                    let total_b = (len1 + len2) as u64;
                    cur_pc = cur_pc.wrapping_add(total_b);
                    cur_pa += total_b;
                    raw_idx += 2;
                    total_fused_exec += 1;
                }
                FusedOp::AddiBranchZero {
                    rd,
                    imm,
                    branch_offset,
                    is_bne,
                    len1,
                    len2,
                } => {
                    let v = r_gpr(&regs, rd).wrapping_add(imm as u64);
                    w_gpr(&mut regs, rd, v);
                    let branch_pc = cur_pc.wrapping_add(len1 as u64);
                    let taken = if is_bne { v != 0 } else { v == 0 };
                    last_pc = branch_pc;
                    cur_pc = if taken {
                        branch_pc.wrapping_add(branch_offset as u64)
                    } else {
                        branch_pc.wrapping_add(len2 as u64)
                    };
                    cur_pa += (len1 + len2) as u64;
                    raw_idx += 2;
                    total_fused_exec += 1;
                }
                FusedOp::Single(dec) => {
                    let step_len = dec.len as u64;
                    let mut next_pc = cur_pc.wrapping_add(step_len);

                    match dec.op {
                        Instr::Addi { rd, rs1, imm } => {
                            let v = r_gpr(&regs, rs1).wrapping_add(imm as u64);
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Add { rd, rs1, rs2 } => {
                            let v = r_gpr(&regs, rs1).wrapping_add(r_gpr(&regs, rs2));
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Sub { rd, rs1, rs2 } => {
                            let v = r_gpr(&regs, rs1).wrapping_sub(r_gpr(&regs, rs2));
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Xor { rd, rs1, rs2 } => {
                            let v = r_gpr(&regs, rs1) ^ r_gpr(&regs, rs2);
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Or { rd, rs1, rs2 } => {
                            let v = r_gpr(&regs, rs1) | r_gpr(&regs, rs2);
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::And { rd, rs1, rs2 } => {
                            let v = r_gpr(&regs, rs1) & r_gpr(&regs, rs2);
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Slli { rd, rs1, shamt } => {
                            let v = r_gpr(&regs, rs1) << (shamt & 0x3F);
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Srli { rd, rs1, shamt } => {
                            let v = r_gpr(&regs, rs1) >> (shamt & 0x3F);
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Srai { rd, rs1, shamt } => {
                            let v = ((r_gpr(&regs, rs1) as i64) >> (shamt & 0x3F)) as u64;
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Xori { rd, rs1, imm } => {
                            let v = r_gpr(&regs, rs1) ^ (imm as u64);
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Ori { rd, rs1, imm } => {
                            let v = r_gpr(&regs, rs1) | (imm as u64);
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Andi { rd, rs1, imm } => {
                            let v = r_gpr(&regs, rs1) & (imm as u64);
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Slti { rd, rs1, imm } => {
                            let v = ((r_gpr(&regs, rs1) as i64) < imm) as u64;
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Sltiu { rd, rs1, imm } => {
                            let v = (r_gpr(&regs, rs1) < (imm as u64)) as u64;
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Slt { rd, rs1, rs2 } => {
                            let v = ((r_gpr(&regs, rs1) as i64) < (r_gpr(&regs, rs2) as i64))
                                as u64;
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Sltu { rd, rs1, rs2 } => {
                            let v = (r_gpr(&regs, rs1) < r_gpr(&regs, rs2)) as u64;
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Sll { rd, rs1, rs2 } => {
                            let sh = (r_gpr(&regs, rs2) & 0x3F) as u32;
                            let v = r_gpr(&regs, rs1) << sh;
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Srl { rd, rs1, rs2 } => {
                            let sh = (r_gpr(&regs, rs2) & 0x3F) as u32;
                            let v = r_gpr(&regs, rs1) >> sh;
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Sra { rd, rs1, rs2 } => {
                            let sh = (r_gpr(&regs, rs2) & 0x3F) as u32;
                            let v = ((r_gpr(&regs, rs1) as i64) >> sh) as u64;
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Lui { rd, imm } => {
                            w_gpr(&mut regs, rd, imm as u64);
                        }
                        Instr::Auipc { rd, imm } => {
                            w_gpr(&mut regs, rd, cur_pc.wrapping_add(imm as u64));
                        }
                        Instr::Addiw { rd, rs1, imm } => {
                            let sum32 = (r_gpr(&regs, rs1) as u32).wrapping_add(imm as u32);
                            w_gpr(&mut regs, rd, (sum32 as i32 as i64) as u64);
                        }
                        Instr::Slliw { rd, rs1, shamt } => {
                            let res32 = (r_gpr(&regs, rs1) as u32) << (shamt & 0x1F);
                            w_gpr(&mut regs, rd, (res32 as i32 as i64) as u64);
                        }
                        Instr::Srliw { rd, rs1, shamt } => {
                            let res32 = (r_gpr(&regs, rs1) as u32) >> (shamt & 0x1F);
                            w_gpr(&mut regs, rd, (res32 as i32 as i64) as u64);
                        }
                        Instr::Sraiw { rd, rs1, shamt } => {
                            let res32 = (r_gpr(&regs, rs1) as i32) >> (shamt & 0x1F);
                            w_gpr(&mut regs, rd, (res32 as i64) as u64);
                        }
                        Instr::Addw { rd, rs1, rs2 } => {
                            let sum32 = (r_gpr(&regs, rs1) as u32)
                                .wrapping_add(r_gpr(&regs, rs2) as u32);
                            w_gpr(&mut regs, rd, (sum32 as i32 as i64) as u64);
                        }
                        Instr::Subw { rd, rs1, rs2 } => {
                            let diff32 = (r_gpr(&regs, rs1) as u32)
                                .wrapping_sub(r_gpr(&regs, rs2) as u32);
                            w_gpr(&mut regs, rd, (diff32 as i32 as i64) as u64);
                        }
                        Instr::Sllw { rd, rs1, rs2 } => {
                            let sh = (r_gpr(&regs, rs2) & 0x1F) as u32;
                            let res32 = (r_gpr(&regs, rs1) as u32) << sh;
                            w_gpr(&mut regs, rd, (res32 as i32 as i64) as u64);
                        }
                        Instr::Srlw { rd, rs1, rs2 } => {
                            let sh = (r_gpr(&regs, rs2) & 0x1F) as u32;
                            let res32 = (r_gpr(&regs, rs1) as u32) >> sh;
                            w_gpr(&mut regs, rd, (res32 as i32 as i64) as u64);
                        }
                        Instr::Sraw { rd, rs1, rs2 } => {
                            let sh = (r_gpr(&regs, rs2) & 0x1F) as u32;
                            let res32 = (r_gpr(&regs, rs1) as i32) >> sh;
                            w_gpr(&mut regs, rd, (res32 as i64) as u64);
                        }
                        Instr::Mul { rd, rs1, rs2 } => {
                            let v = r_gpr(&regs, rs1).wrapping_mul(r_gpr(&regs, rs2));
                            w_gpr(&mut regs, rd, v);
                        }
                        Instr::Mulw { rd, rs1, rs2 } => {
                            let a = r_gpr(&regs, rs1) as i32;
                            let b = r_gpr(&regs, rs2) as i32;
                            w_gpr(&mut regs, rd, (a.wrapping_mul(b) as i64) as u64);
                        }

                        // Fast-path RAM Loads via `uDTLB`
                        Instr::Ld { rd, rs1, offset } => {
                            let vaddr = r_gpr(&regs, rs1).wrapping_add(offset as u64);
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
                            if sv39_fetch
                                && harts[hart_id].uitlb.tlb_gen != decode_cache.hw_tlb_gen
                                && !block_itlb_preverified
                            {
                                record_tlb_on_soft_hit_burst(
                                    bus,
                                    decode_cache,
                                    &mut harts[hart_id].uitlb,
                                    block_start_pc,
                                    satp,
                                );
                                block_itlb_preverified = true;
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
                            w_gpr(&mut regs, rd, val);
                            last_mem = Some((paddr, false));
                        }
                        Instr::Lw { rd, rs1, offset } | Instr::Lwu { rd, rs1, offset } => {
                            let vaddr = r_gpr(&regs, rs1).wrapping_add(offset as u64);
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
                            if sv39_fetch
                                && harts[hart_id].uitlb.tlb_gen != decode_cache.hw_tlb_gen
                                && !block_itlb_preverified
                            {
                                record_tlb_on_soft_hit_burst(
                                    bus,
                                    decode_cache,
                                    &mut harts[hart_id].uitlb,
                                    block_start_pc,
                                    satp,
                                );
                                block_itlb_preverified = true;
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
                            let val =
                                u32::from_le_bytes([s[off], s[off + 1], s[off + 2], s[off + 3]]);
                            record_l1d_fast(bus, decode_cache, paddr, false);
                            let ext = if matches!(dec.op, Instr::Lw { .. }) {
                                (val as i32 as i64) as u64
                            } else {
                                val as u64
                            };
                            w_gpr(&mut regs, rd, ext);
                            last_mem = Some((paddr, false));
                        }
                        Instr::Lh { rd, rs1, offset } | Instr::Lhu { rd, rs1, offset } => {
                            let vaddr = r_gpr(&regs, rs1).wrapping_add(offset as u64);
                            if (vaddr & 1) != 0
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
                            if sv39_fetch
                                && harts[hart_id].uitlb.tlb_gen != decode_cache.hw_tlb_gen
                                && !block_itlb_preverified
                            {
                                record_tlb_on_soft_hit_burst(
                                    bus,
                                    decode_cache,
                                    &mut harts[hart_id].uitlb,
                                    block_start_pc,
                                    satp,
                                );
                                block_itlb_preverified = true;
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
                            let val = u16::from_le_bytes([s[off], s[off + 1]]);
                            record_l1d_fast(bus, decode_cache, paddr, false);
                            let ext = if matches!(dec.op, Instr::Lh { .. }) {
                                (val as i16 as i64) as u64
                            } else {
                                val as u64
                            };
                            w_gpr(&mut regs, rd, ext);
                            last_mem = Some((paddr, false));
                        }
                        Instr::Lb { rd, rs1, offset } | Instr::Lbu { rd, rs1, offset } => {
                            let vaddr = r_gpr(&regs, rs1).wrapping_add(offset as u64);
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
                            if sv39_fetch
                                && harts[hart_id].uitlb.tlb_gen != decode_cache.hw_tlb_gen
                                && !block_itlb_preverified
                            {
                                record_tlb_on_soft_hit_burst(
                                    bus,
                                    decode_cache,
                                    &mut harts[hart_id].uitlb,
                                    block_start_pc,
                                    satp,
                                );
                                block_itlb_preverified = true;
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
                            let ext = if matches!(dec.op, Instr::Lb { .. }) {
                                (val as i8 as i64) as u64
                            } else {
                                val as u64
                            };
                            w_gpr(&mut regs, rd, ext);
                            last_mem = Some((paddr, false));
                        }

                        // Fast-path RAM Stores via `uDTLB` (only to pure data pages, never code or PTE pages!)
                        Instr::Sd { rs1, rs2, offset } => {
                            let vaddr = r_gpr(&regs, rs1).wrapping_add(offset as u64);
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
                            if sv39_fetch
                                && harts[hart_id].uitlb.tlb_gen != decode_cache.hw_tlb_gen
                                && !block_itlb_preverified
                            {
                                record_tlb_on_soft_hit_burst(
                                    bus,
                                    decode_cache,
                                    &mut harts[hart_id].uitlb,
                                    block_start_pc,
                                    satp,
                                );
                                block_itlb_preverified = true;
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
                            let val = r_gpr(&regs, rs2);
                            let off = (paddr - DRAM_BASE) as usize;
                            bus.dram.as_mut_slice()[off..off + 8]
                                .copy_from_slice(&val.to_le_bytes());
                            record_l1d_fast(bus, decode_cache, paddr, true);
                            if harts.len() > 1 {
                                invalidate_reservations(harts, paddr, Some(hart_id));
                            }
                            last_mem = Some((paddr, true));
                        }
                        Instr::Sw { rs1, rs2, offset } => {
                            let vaddr = r_gpr(&regs, rs1).wrapping_add(offset as u64);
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
                            if sv39_fetch
                                && harts[hart_id].uitlb.tlb_gen != decode_cache.hw_tlb_gen
                                && !block_itlb_preverified
                            {
                                record_tlb_on_soft_hit_burst(
                                    bus,
                                    decode_cache,
                                    &mut harts[hart_id].uitlb,
                                    block_start_pc,
                                    satp,
                                );
                                block_itlb_preverified = true;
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
                            let val = r_gpr(&regs, rs2) as u32;
                            let off = (paddr - DRAM_BASE) as usize;
                            bus.dram.as_mut_slice()[off..off + 4]
                                .copy_from_slice(&val.to_le_bytes());
                            record_l1d_fast(bus, decode_cache, paddr, true);
                            if harts.len() > 1 {
                                invalidate_reservations(harts, paddr, Some(hart_id));
                            }
                            last_mem = Some((paddr, true));
                        }
                        Instr::Sh { rs1, rs2, offset } => {
                            let vaddr = r_gpr(&regs, rs1).wrapping_add(offset as u64);
                            if (vaddr & 1) != 0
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
                            if sv39_fetch
                                && harts[hart_id].uitlb.tlb_gen != decode_cache.hw_tlb_gen
                                && !block_itlb_preverified
                            {
                                record_tlb_on_soft_hit_burst(
                                    bus,
                                    decode_cache,
                                    &mut harts[hart_id].uitlb,
                                    block_start_pc,
                                    satp,
                                );
                                block_itlb_preverified = true;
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
                            let val = r_gpr(&regs, rs2) as u16;
                            let off = (paddr - DRAM_BASE) as usize;
                            bus.dram.as_mut_slice()[off..off + 2]
                                .copy_from_slice(&val.to_le_bytes());
                            record_l1d_fast(bus, decode_cache, paddr, true);
                            if harts.len() > 1 {
                                invalidate_reservations(harts, paddr, Some(hart_id));
                            }
                            last_mem = Some((paddr, true));
                        }
                        Instr::Sb { rs1, rs2, offset } => {
                            let vaddr = r_gpr(&regs, rs1).wrapping_add(offset as u64);
                            if !soft_tlb_matches(
                                &harts[hart_id].udtlb_w,
                                vaddr,
                                satp,
                                eff_data_priv,
                                mstatus,
                                g_epoch,
                            ) || !harts[hart_id].udtlb_w.is_ram
                            {
                                break;
                            }
                            let paddr = harts[hart_id].udtlb_w.ppage | (vaddr & 0xFFF);
                            if decode_cache.is_special_phys_page(paddr) {
                                break;
                            }
                            if sv39_fetch
                                && harts[hart_id].uitlb.tlb_gen != decode_cache.hw_tlb_gen
                                && !block_itlb_preverified
                            {
                                record_tlb_on_soft_hit_burst(
                                    bus,
                                    decode_cache,
                                    &mut harts[hart_id].uitlb,
                                    block_start_pc,
                                    satp,
                                );
                                block_itlb_preverified = true;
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
                            let val = r_gpr(&regs, rs2) as u8;
                            bus.dram.as_mut_slice()[(paddr - DRAM_BASE) as usize] = val;
                            record_l1d_fast(bus, decode_cache, paddr, true);
                            if harts.len() > 1 {
                                invalidate_reservations(harts, paddr, Some(hart_id));
                            }
                            last_mem = Some((paddr, true));
                        }

                        // Terminal Branches & Jumps
                        Instr::Beq { rs1, rs2, offset } => {
                            if r_gpr(&regs, rs1) == r_gpr(&regs, rs2) {
                                next_pc = cur_pc.wrapping_add(offset as u64);
                            }
                        }
                        Instr::Bne { rs1, rs2, offset } => {
                            if r_gpr(&regs, rs1) != r_gpr(&regs, rs2) {
                                next_pc = cur_pc.wrapping_add(offset as u64);
                            }
                        }
                        Instr::Blt { rs1, rs2, offset } => {
                            if (r_gpr(&regs, rs1) as i64) < (r_gpr(&regs, rs2) as i64) {
                                next_pc = cur_pc.wrapping_add(offset as u64);
                            }
                        }
                        Instr::Bge { rs1, rs2, offset } => {
                            if (r_gpr(&regs, rs1) as i64) >= (r_gpr(&regs, rs2) as i64) {
                                next_pc = cur_pc.wrapping_add(offset as u64);
                            }
                        }
                        Instr::Bltu { rs1, rs2, offset } => {
                            if r_gpr(&regs, rs1) < r_gpr(&regs, rs2) {
                                next_pc = cur_pc.wrapping_add(offset as u64);
                            }
                        }
                        Instr::Bgeu { rs1, rs2, offset } => {
                            if r_gpr(&regs, rs1) >= r_gpr(&regs, rs2) {
                                next_pc = cur_pc.wrapping_add(offset as u64);
                            }
                        }
                        Instr::Jal { rd, offset } => {
                            let target = cur_pc.wrapping_add(offset as u64);
                            w_gpr(&mut regs, rd, cur_pc.wrapping_add(step_len));
                            next_pc = target;
                        }
                        Instr::Jalr { rd, rs1, offset } => {
                            let base = r_gpr(&regs, rs1);
                            let target = base.wrapping_add(offset as u64) & !1;
                            w_gpr(&mut regs, rd, cur_pc.wrapping_add(step_len));
                            next_pc = target;
                        }
                        Instr::Fence => {}

                        other => {
                            if let Some((rd, val)) = eval_rva23_op(other, &regs) {
                                w_gpr(&mut regs, rd, val);
                            } else {
                                break;
                            }
                        }
                    }

                    last_pc = cur_pc;
                    cur_pc = next_pc;
                    cur_pa += step_len;
                    raw_idx += 1;
                }
            }
        }

        if raw_idx == 0 {
            if !was_dc_hit {
                decode_cache.discard_unretired_new_slot(slot_idx);
            }
            break 'chain;
        }

        let block_retired = raw_idx;
        let br_u64 = block_retired as u64;
        if was_dc_hit {
            decode_cache.stats.hits += br_u64;
        } else {
            decode_cache.stats.misses += 1;
            decode_cache.stats.hits += br_u64 - 1;
        }

        // Batch ITLB accounting for this block
        if sv39_fetch {
            if block_itlb_preverified {
                if br_u64 > 1 {
                    bus.cache.tlb.stats.accesses += br_u64 - 1;
                    bus.cache.tlb.stats.hits += br_u64 - 1;
                }
            } else if harts[hart_id].uitlb.tlb_gen == decode_cache.hw_tlb_gen {
                bus.cache.tlb.stats.accesses += br_u64;
                bus.cache.tlb.stats.hits += br_u64;
            } else {
                record_tlb_on_soft_hit_burst(
                    bus,
                    decode_cache,
                    &mut harts[hart_id].uitlb,
                    block_start_pc,
                    satp,
                );
                if br_u64 > 1 {
                    bus.cache.tlb.stats.accesses += br_u64 - 1;
                    bus.cache.tlb.stats.hits += br_u64 - 1;
                }
            }
        }

        // Batch L1-I accounting for this block
        if decode_cache.slots[slot_idx].verified_l1i_gen == decode_cache.l1i_gen
            && bus.cache.l1i.config.line_bytes == 64
        {
            bus.cache.l1i.stats.accesses += br_u64;
            bus.cache.l1i.stats.hits += br_u64;
        } else {
            let mut pa = block_start_pa;
            let mut all_hit = true;
            for k in 0..block_retired {
                let ilen = decode_cache.slots[slot_idx].instrs[k].len as u64;
                if !record_l1i_tracked(bus, decode_cache, pa) {
                    all_hit = false;
                }
                pa += ilen;
            }
            if all_hit && block_retired == block_len {
                decode_cache.mark_block_l1i_verified(
                    slot_idx,
                    block_start_pa,
                    decode_cache.l1i_gen,
                );
            }
        }

        last_decoded = Some(decode_cache.slots[slot_idx].instrs[block_retired - 1]);
        total_retired += br_u64;

        if block_retired < block_len {
            let b = &decode_cache.slots[slot_idx];
            stop_cursor = Some(BlockCursor {
                slot: slot_idx,
                block_start_paddr: block_start_pa,
                expected_pc: cur_pc,
                current_paddr: cur_pa,
                instr_idx: block_retired as u8,
                global_epoch: b.global_epoch,
                page_epoch: b.page_epoch,
            });
            break 'chain;
        }
    }

    if total_retired == 0 {
        return BurstOutcome::FallbackSingleStep;
    }

    harts[hart_id].gpr = regs;
    harts[hart_id].pc = cur_pc;
    harts[hart_id].priv_cycles[start_priv as usize] =
        harts[hart_id].priv_cycles[start_priv as usize].wrapping_add(total_retired);
    harts[hart_id].csrs.mcycle = harts[hart_id].csrs.mcycle.wrapping_add(total_retired);
    harts[hart_id].csrs.minstret = harts[hart_id].csrs.minstret.wrapping_add(total_retired);
    decode_cache.fused_pairs_executed = decode_cache
        .fused_pairs_executed
        .wrapping_add(total_fused_exec);
    harts[hart_id].block_cursor = stop_cursor;

    BurstOutcome::Retired {
        count: total_retired,
        last_pc,
        next_pc: cur_pc,
        priv_mode: start_priv,
        last_decoded: last_decoded.expect("total_retired >= 1 guarantees last_decoded"),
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
                let res = a.checked_div(b).unwrap_or(u64::MAX);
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
                let res = a.checked_div(b).map_or(u64::MAX, |q| (q as i32 as i64) as u64);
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
                if csr == CSR_SIP && (src & MIE_SSIE) == 0 {
                    bus.clint.set_msip_for(hart_id, 0);
                }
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
                    let rmw_base = if matches!(csr, CSR_MIP | CSR_SIP) {
                        harts[hart_id].csrs.mip_sw
                    } else {
                        old
                    };
                    let satp_changed = harts[hart_id].csrs.write_unchecked(
                        csr,
                        rmw_base | src,
                        clint_mtime,
                    );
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
                    let rmw_base = if matches!(csr, CSR_MIP | CSR_SIP) {
                        harts[hart_id].csrs.mip_sw
                    } else {
                        old
                    };
                    let new_val = rmw_base & !src;
                    let satp_changed =
                        harts[hart_id].csrs.write_unchecked(csr, new_val, clint_mtime);
                    if csr == CSR_SIP && (src & MIE_SSIE) != 0 {
                        bus.clint.set_msip_for(hart_id, 0);
                    }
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
                if csr == CSR_SIP && (src & MIE_SSIE) == 0 {
                    bus.clint.set_msip_for(hart_id, 0);
                }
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
                    let rmw_base = if matches!(csr, CSR_MIP | CSR_SIP) {
                        harts[hart_id].csrs.mip_sw
                    } else {
                        old
                    };
                    let satp_changed = harts[hart_id].csrs.write_unchecked(
                        csr,
                        rmw_base | src,
                        clint_mtime,
                    );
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
                    let rmw_base = if matches!(csr, CSR_MIP | CSR_SIP) {
                        harts[hart_id].csrs.mip_sw
                    } else {
                        old
                    };
                    let new_val = rmw_base & !src;
                    let satp_changed =
                        harts[hart_id].csrs.write_unchecked(csr, new_val, clint_mtime);
                    if csr == CSR_SIP && (src & MIE_SSIE) != 0 {
                        bus.clint.set_msip_for(hart_id, 0);
                    }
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
                    Some(extract_vpn_for_satp(
                        harts[hart_id].read_gpr(rs1),
                        harts[hart_id].csrs.satp,
                    ))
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

            // ================================================================
            // RVA22 / RVA23: Zba (8) + Zbb (24) + Zicond (2) Instructions
            // ================================================================
            other => {
                if let Some((rd, val)) = eval_rva23_op(other, &harts[hart_id].gpr) {
                    harts[hart_id].write_gpr(rd, val);
                } else {
                    return Err((
                        Exception::IllegalInstruction(decoded.raw),
                        decoded.raw as u64,
                    ));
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

    let pmp_active = hart.csrs.pmp_active;
    let pmp_regs = if pmp_active {
        Some((hart.csrs.pmpcfg0, hart.csrs.pmpcfg2, &hart.csrs.pmpaddr))
    } else {
        None
    };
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
        pmp_regs,
    )
    .map_err(|e| (e, vaddr))?;

    if pmp_active
        && !check_pmp_access(
            hart.csrs.pmpcfg0,
            hart.csrs.pmpcfg2,
            &hart.csrs.pmpaddr,
            paddr,
            width as u8,
            eff_priv.as_u8(),
            BusAccessKind::Load,
        )
    {
        return Err((Exception::LoadAccessFault, vaddr));
    }

    if dc_enabled {
        if was_tlb_miss {
            decode_cache.bump_tlb_gen();
        }
        if !pmp_active
            || pmp_allows_full_4k_page(
                hart.csrs.pmpcfg0,
                hart.csrs.pmpcfg2,
                &hart.csrs.pmpaddr,
                paddr & !0xFFF,
                eff_priv.as_u8(),
                BusAccessKind::Load,
            )
        {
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

    let pmp_active = hart.csrs.pmp_active;
    let pmp_regs = if pmp_active {
        Some((hart.csrs.pmpcfg0, hart.csrs.pmpcfg2, &hart.csrs.pmpaddr))
    } else {
        None
    };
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
        pmp_regs,
    )
    .map_err(|e| (e, vaddr))?;

    if pmp_active
        && !check_pmp_access(
            hart.csrs.pmpcfg0,
            hart.csrs.pmpcfg2,
            &hart.csrs.pmpaddr,
            paddr,
            width as u8,
            eff_priv.as_u8(),
            BusAccessKind::Store,
        )
    {
        return Err((Exception::StoreAccessFault, vaddr));
    }

    if dc_enabled {
        if was_tlb_miss {
            decode_cache.bump_tlb_gen();
        }
        if !pmp_active
            || pmp_allows_full_4k_page(
                hart.csrs.pmpcfg0,
                hart.csrs.pmpcfg2,
                &hart.csrs.pmpaddr,
                paddr & !0xFFF,
                eff_priv.as_u8(),
                BusAccessKind::Store,
            )
        {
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
            // A writable leaf in Sv39 / PMP (`!R && W` is reserved) also satisfies read permissions,
            // and `PTE_A | PTE_D` are both now set in DRAM!
            hart.udtlb_r = entry;
        }
    }
    Ok(paddr)
}
