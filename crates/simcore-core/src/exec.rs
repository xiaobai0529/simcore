//! RV64IMAC + Zicsr + Zifencei + Privileged Instruction Execution Engine (`exec.rs`).
//!
//! Executes one cycle for a single SMP Hart:
//! 1. Evaluates pending/enabled hardware & software interrupts (`CLINT`, `PLIC`, `SimSBI` timer/IPI).
//! 2. Fetches & decodes instructions via [`DecodeCache`] or Sv39 cross-page parcel fetch.
//! 3. Executes RV64I, RV64M (with spec-accurate signed overflow / div-by-zero semantics),
//!    RV64A (`lr.w`/`sc.w`/`lr.d`/`sc.d` with cross-hart reservation invalidation + all 18 `amo*` ops),
//!    RVC (`len = 2` PC/link arithmetic), Zicsr, Zifencei, `mret`/`sret`/`wfi`/`sfence.vma`,
//!    `SimSBI` calls, `ebreak` halt handling, and QEMU `virt` `SiFive Test` Finisher MMIO (`0x0010_0000`).

use crate::decode_cache::DecodeCache;
use crate::hart::{BlockCursor, HartState};
use crate::machine::{MachineConfig, StepTrace, TrapRecord};
use crate::mmu::{effective_data_priv, translate_vaddr, MmuAccessKind};
use crate::sbi::{
    handle_sbi_ecall, is_modern_sbi_eid, is_supported_sbi_eid, MachineExit, SbiOutcome,
};
use simcore_hw::{BusAccessKind, BusError, SystemBus, DRAM_BASE};
use simcore_isa::{
    decode, DecodedInstr, Exception, Instr, PrivMode, Trap, STATUS_TVM, STATUS_TW,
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
fn phys_read_u8(bus: &mut SystemBus, paddr: u64) -> Result<u8, Exception> {
    if (SIFIVE_TEST_BASE..SIFIVE_TEST_BASE + SIFIVE_TEST_SIZE).contains(&paddr) {
        return Ok(0);
    }
    bus.read_u8(paddr, BusAccessKind::Load)
        .map_err(map_bus_err_load)
}

#[inline]
fn phys_read_u16(bus: &mut SystemBus, paddr: u64) -> Result<u16, Exception> {
    if (SIFIVE_TEST_BASE..SIFIVE_TEST_BASE + SIFIVE_TEST_SIZE).contains(&paddr) {
        return if (paddr & 1) != 0 {
            Err(Exception::LoadAddrMisaligned)
        } else {
            Ok(0)
        };
    }
    bus.read_u16(paddr, BusAccessKind::Load)
        .map_err(map_bus_err_load)
}

#[inline]
fn phys_read_u32(bus: &mut SystemBus, paddr: u64) -> Result<u32, Exception> {
    if (SIFIVE_TEST_BASE..SIFIVE_TEST_BASE + SIFIVE_TEST_SIZE).contains(&paddr) {
        return if (paddr & 3) != 0 {
            Err(Exception::LoadAddrMisaligned)
        } else {
            Ok(0)
        };
    }
    bus.read_u32(paddr, BusAccessKind::Load)
        .map_err(map_bus_err_load)
}

#[inline]
fn phys_read_u64(bus: &mut SystemBus, paddr: u64) -> Result<u64, Exception> {
    if (SIFIVE_TEST_BASE..SIFIVE_TEST_BASE + SIFIVE_TEST_SIZE).contains(&paddr) {
        return if (paddr & 7) != 0 {
            Err(Exception::LoadAddrMisaligned)
        } else {
            Ok(0)
        };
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
    bus.write_u8(paddr, val).map_err(map_bus_err_store)?;
    decode_cache.notify_phys_write(paddr, 1);
    invalidate_reservations(harts, paddr, Some(acting_hart));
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
    bus.write_u16(paddr, val).map_err(map_bus_err_store)?;
    decode_cache.notify_phys_write(paddr, 2);
    invalidate_reservations(harts, paddr, Some(acting_hart));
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
    bus.write_u32(paddr, val).map_err(map_bus_err_store)?;
    decode_cache.notify_phys_write(paddr, 4);
    invalidate_reservations(harts, paddr, Some(acting_hart));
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
    bus.write_u64(paddr, val).map_err(map_bus_err_store)?;
    decode_cache.notify_phys_write(paddr, 8);
    invalidate_reservations(harts, paddr, Some(acting_hart));
    Ok(None)
}

/// Fetches and decodes one RV64IMAC instruction at `pc` for `harts[hart_id]`, consulting [`DecodeCache`]
/// when enabled while maintaining bit-exact L1-I/L2/TLB profiling statistics.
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

    // 1. Ultra-fast intra-block cursor path (stays within the same 4 KiB physical page).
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
                if priv_mode != PrivMode::Machine && (satp >> 60) == 8 {
                    let vpn_full = (pc >> 12) & ((1u64 << 27) - 1);
                    let asid = ((satp >> 44) & 0xFFFF) as u16;
                    bus.cache.record_tlb_lookup(vpn_full, asid);
                }
                bus.cache
                    .record_access(cur.current_paddr, BusAccessKind::Fetch);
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

    // 2. Single-page fast path (`(pc & 0xFFF) <= 0xFFC`).
    if (pc & 0xFFF) <= 0xFFC {
        let paddr = translate_vaddr(bus, pc, MmuAccessKind::Fetch, priv_mode, mstatus, satp)
            .map_err(|e| (e, pc))?;

        let dram_end = DRAM_BASE + bus.dram.size() as u64;
        if paddr >= DRAM_BASE && paddr + 4 <= dram_end {
            if decode_cache.is_enabled() {
                bus.cache.record_access(paddr, BusAccessKind::Fetch);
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
    let paddr_lo = translate_vaddr(bus, pc, MmuAccessKind::Fetch, priv_mode, mstatus, satp)
        .map_err(|e| (e, pc))?;
    let lo16 = bus
        .read_u16(paddr_lo, BusAccessKind::Fetch)
        .map_err(|_| (Exception::InstructionAccessFault, pc))?;

    if (lo16 & 0b11) != 0b11 {
        return decode(&lo16.to_le_bytes()).map_err(|exc| (exc, fault_tval_for_fetch(exc, pc)));
    }

    let pc_hi = pc.wrapping_add(2);
    let paddr_hi = translate_vaddr(bus, pc_hi, MmuAccessKind::Fetch, priv_mode, mstatus, satp)
        .map_err(|e| (e, pc_hi))?;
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

/// Steps `harts[hart_id]` by one cycle.
pub fn step_hart_once(
    cycle: u64,
    hart_id: usize,
    harts: &mut [HartState],
    bus: &mut SystemBus,
    decode_cache: &mut DecodeCache,
    config: &MachineConfig,
) -> HartStepOutcome {
    let hw_irq = bus.irq_state_for_hart(hart_id);
    let clint_mtime = bus.clint.mtime();

    // 1. Check asynchronous interrupts (also wakes `wfi` when `mip & mie != 0`).
    if let Some(intr) =
        harts[hart_id].check_pending_interrupt(hw_irq, clint_mtime, config.enable_sbi)
    {
        let start_pc = harts[hart_id].pc;
        let start_priv = harts[hart_id].priv_mode;
        harts[hart_id].record_cycle();
        let rec = record_trap_into_hart(cycle, &mut harts[hart_id], Trap::Interrupt(intr), start_pc, 0);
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

    // Helper closure-like result for synchronous execution exceptions `(Exception, tval)`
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
                let paddr = translate_load(&harts[hart_id], bus, vaddr, 1)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u8(bus, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, (val as i8 as i64) as u64);
            }
            Instr::Lbu { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let paddr = translate_load(&harts[hart_id], bus, vaddr, 1)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u8(bus, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, val as u64);
            }
            Instr::Lh { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let paddr = translate_load(&harts[hart_id], bus, vaddr, 2)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u16(bus, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, (val as i16 as i64) as u64);
            }
            Instr::Lhu { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let paddr = translate_load(&harts[hart_id], bus, vaddr, 2)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u16(bus, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, val as u64);
            }
            Instr::Lw { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let paddr = translate_load(&harts[hart_id], bus, vaddr, 4)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u32(bus, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, (val as i32 as i64) as u64);
            }
            Instr::Lwu { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let paddr = translate_load(&harts[hart_id], bus, vaddr, 4)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u32(bus, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, val as u64);
            }
            Instr::Ld { rd, rs1, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let paddr = translate_load(&harts[hart_id], bus, vaddr, 8)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u64(bus, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].write_gpr(rd, val);
            }

            // ================================================================
            // Stores
            // ================================================================
            Instr::Sb { rs1, rs2, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let val = harts[hart_id].read_gpr(rs2) as u8;
                let paddr = translate_store(&harts[hart_id], bus, vaddr, 1)?;
                mem_paddr = Some(paddr);
                mem_is_write = true;
                pending_exit = phys_write_u8(bus, decode_cache, harts, hart_id, paddr, val)
                    .map_err(|e| (e, vaddr))?;
            }
            Instr::Sh { rs1, rs2, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let val = harts[hart_id].read_gpr(rs2) as u16;
                let paddr = translate_store(&harts[hart_id], bus, vaddr, 2)?;
                mem_paddr = Some(paddr);
                mem_is_write = true;
                pending_exit = phys_write_u16(bus, decode_cache, harts, hart_id, paddr, val)
                    .map_err(|e| (e, vaddr))?;
            }
            Instr::Sw { rs1, rs2, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let val = harts[hart_id].read_gpr(rs2) as u32;
                let paddr = translate_store(&harts[hart_id], bus, vaddr, 4)?;
                mem_paddr = Some(paddr);
                mem_is_write = true;
                pending_exit = phys_write_u32(bus, decode_cache, harts, hart_id, paddr, val)
                    .map_err(|e| (e, vaddr))?;
            }
            Instr::Sd { rs1, rs2, offset } => {
                let vaddr = harts[hart_id].read_gpr(rs1).wrapping_add(offset as u64);
                let val = harts[hart_id].read_gpr(rs2);
                let paddr = translate_store(&harts[hart_id], bus, vaddr, 8)?;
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
                let paddr = translate_load(&harts[hart_id], bus, vaddr, 4)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u32(bus, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].lr_reservation = Some(paddr);
                harts[hart_id].write_gpr(rd, (val as i32 as i64) as u64);
            }
            Instr::ScW { rd, rs1, rs2, .. } => {
                let vaddr = harts[hart_id].read_gpr(rs1);
                let store_val = harts[hart_id].read_gpr(rs2) as u32;
                let paddr = translate_store(&harts[hart_id], bus, vaddr, 4)?;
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
                let paddr = translate_load(&harts[hart_id], bus, vaddr, 8)?;
                mem_paddr = Some(paddr);
                let val = phys_read_u64(bus, paddr).map_err(|e| (e, vaddr))?;
                harts[hart_id].lr_reservation = Some(paddr);
                harts[hart_id].write_gpr(rd, val);
            }
            Instr::ScD { rd, rs1, rs2, .. } => {
                let vaddr = harts[hart_id].read_gpr(rs1);
                let store_val = harts[hart_id].read_gpr(rs2);
                let paddr = translate_store(&harts[hart_id], bus, vaddr, 8)?;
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
                let paddr = translate_store(&harts[hart_id], bus, vaddr, 4)?;
                mem_paddr = Some(paddr);
                mem_is_write = true;
                let old = phys_read_u32(bus, paddr).map_err(|e| {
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
                let paddr = translate_store(&harts[hart_id], bus, vaddr, 8)?;
                mem_paddr = Some(paddr);
                mem_is_write = true;
                let old = phys_read_u64(bus, paddr).map_err(|e| {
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
                if satp_changed {
                    harts[hart_id].block_cursor = None;
                }
                harts[hart_id].write_gpr(rd, old);
            }
            Instr::Csrrs { rd, rs1, csr } => {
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
                    if satp_changed {
                        harts[hart_id].block_cursor = None;
                    }
                }
                harts[hart_id].write_gpr(rd, old);
            }
            Instr::Csrrc { rd, rs1, csr } => {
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
                    if satp_changed {
                        harts[hart_id].block_cursor = None;
                    }
                }
                harts[hart_id].write_gpr(rd, old);
            }
            Instr::Csrrwi { rd, zimm, csr } => {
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
                if satp_changed {
                    harts[hart_id].block_cursor = None;
                }
                harts[hart_id].write_gpr(rd, old);
            }
            Instr::Csrrsi { rd, zimm, csr } => {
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
                    if satp_changed {
                        harts[hart_id].block_cursor = None;
                    }
                }
                harts[hart_id].write_gpr(rd, old);
            }
            Instr::Csrrci { rd, zimm, csr } => {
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
                    if satp_changed {
                        harts[hart_id].block_cursor = None;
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
                harts[hart_id].block_cursor = None;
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
                harts[hart_id].block_cursor = None;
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
                let target_priv = harts[hart_id].trap_target_priv(Trap::Exception(Exception::Breakpoint));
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
    hart: &HartState,
    bus: &mut SystemBus,
    vaddr: u64,
    width: u64,
) -> Result<u64, (Exception, u64)> {
    if (vaddr & (width - 1)) != 0 {
        return Err((Exception::LoadAddrMisaligned, vaddr));
    }
    let eff_priv = effective_data_priv(hart.priv_mode, hart.csrs.mstatus);
    translate_vaddr(
        bus,
        vaddr,
        MmuAccessKind::Load,
        eff_priv,
        hart.csrs.mstatus,
        hart.csrs.satp,
    )
    .map_err(|e| (e, vaddr))
}

#[inline]
fn translate_store(
    hart: &HartState,
    bus: &mut SystemBus,
    vaddr: u64,
    width: u64,
) -> Result<u64, (Exception, u64)> {
    if (vaddr & (width - 1)) != 0 {
        return Err((Exception::StoreAddrMisaligned, vaddr));
    }
    let eff_priv = effective_data_priv(hart.priv_mode, hart.csrs.mstatus);
    translate_vaddr(
        bus,
        vaddr,
        MmuAccessKind::Store,
        eff_priv,
        hart.csrs.mstatus,
        hart.csrs.satp,
    )
    .map_err(|e| (e, vaddr))
}
