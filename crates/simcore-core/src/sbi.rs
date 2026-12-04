//! Built-in `SimSBI` v0.2 / v1.0 Supervisor Binary Interface Firmware (`sbi.rs`).
//!
//! Provides zero-ROM-overhead M-mode firmware services for S-mode OS kernels (OpenEuler,
//! Linux, rCore, xv6-riscv, and SimCore SMP labs):
//! - **Legacy v0.1**: `0x00` (`set_timer`), `0x01` (`console_putchar`), `0x02` (`console_getchar`),
//!   `0x03` (`clear_ipi`), `0x08` (`shutdown`)
//! - **Base (`0x10`)**: spec version (`v1.0`), implementation ID/version, `probe_extension`,
//!   `mvendorid` / `marchid` / `mimpid`
//! - **Timer (`0x54494D45`, `"TIME"`)**: `sbi_set_timer` programming per-hart `CLINT.mtimecmp` & clearing `STIP`
//! - **IPI (`0x735049`, `"sPI"`)**: `sbi_send_ipi` asserting `CLINT.msip` + `sip.SSIP` & waking `WFI`
//! - **RFENCE (`0x5246454E`, `"RFEN"`)**: remote I-Cache & Sv39 TLB shootdown
//! - **HSM (`0x48534D`, `"HSM"`)**: `hart_start`, `hart_stop`, `hart_get_status`, `hart_suspend`
//! - **SRST (`0x53525354`, `"SRST"`)**: `sbi_system_reset` -> [`MachineExit::Shutdown`]
//! - **DBCN (`0x4442434E`, `"DBCN"`)**: `debug_console_write_byte`

use crate::csr_file::{SIMCORE_MARCHID, SIMCORE_MIMPID};
use crate::decode_cache::DecodeCache;
use crate::hart::HartState;
use simcore_hw::{SystemBus, UART0_IRQ};

// ============================================================================
// SBI Extension IDs (EIDs) & Error Codes
// ============================================================================

/// Legacy SBI v0.1 `set_timer` (`EID = 0x00`).
pub const SBI_EID_LEGACY_SET_TIMER: u64 = 0x00;
/// Legacy SBI v0.1 `console_putchar` (`EID = 0x01`).
pub const SBI_EID_LEGACY_PUTCHAR: u64 = 0x01;
/// Legacy SBI v0.1 `console_getchar` (`EID = 0x02`).
pub const SBI_EID_LEGACY_GETCHAR: u64 = 0x02;
/// Legacy SBI v0.1 `clear_ipi` (`EID = 0x03`).
pub const SBI_EID_LEGACY_CLEAR_IPI: u64 = 0x03;
/// Legacy SBI v0.1 `shutdown` (`EID = 0x08`).
pub const SBI_EID_LEGACY_SHUTDOWN: u64 = 0x08;

/// SBI v0.2+ Base Extension (`EID = 0x10`).
pub const SBI_EID_BASE: u64 = 0x10;
/// SBI Timer Extension (`"TIME"` = `0x54494D45`).
pub const SBI_EID_TIME: u64 = 0x5449_4D45;
/// SBI IPI Extension (`"sPI"` = `0x00735049`).
pub const SBI_EID_IPI: u64 = 0x0073_5049;
/// SBI RFENCE Extension (`"RFEN"` = `0x5246454E`).
pub const SBI_EID_RFENCE: u64 = 0x5246_454E;
/// SBI Hart State Management Extension (`"HSM"` = `0x0048534D`).
pub const SBI_EID_HSM: u64 = 0x0048_534D;
/// SBI System Reset Extension (`"SRST"` = `0x53525354`).
pub const SBI_EID_SRST: u64 = 0x5352_5354;
/// SBI Debug Console Extension (`"DBCN"` = `0x4442434E`).
pub const SBI_EID_DBCN: u64 = 0x4442_434E;

/// SBI v1.0 specification version encoding (`major = 1` in bits `30:24`, `minor = 0`).
pub const SBI_SPEC_VERSION_1_0: u64 = 1 << 24;

/// SBI standard return code: Completed successfully (`0`).
pub const SBI_SUCCESS: i64 = 0;
/// SBI standard return code: Failed (`-1`).
pub const SBI_ERR_FAILED: i64 = -1;
/// SBI standard return code: Not supported (`-2`).
pub const SBI_ERR_NOT_SUPPORTED: i64 = -2;
/// SBI standard return code: Invalid parameter (`-3`).
pub const SBI_ERR_INVALID_PARAM: i64 = -3;
/// SBI standard return code: Invalid address (`-5`).
pub const SBI_ERR_INVALID_ADDRESS: i64 = -5;
/// SBI standard return code: Already available (`-6`).
pub const SBI_ERR_ALREADY_AVAILABLE: i64 = -6;

/// Reason why the simulated machine cleanly halted or terminated execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineExit {
    /// Clean system shutdown via SimSBI Legacy `0x08`, `SRST` (`0x53525354`), or Finisher Reset.
    Shutdown {
        /// Exit / reset reason code (`0` for normal poweroff, `a1` for `SRST`).
        code: u64,
    },
    /// Unhandled `ebreak` (or `halt_on_ebreak`) halted execution cleanly.
    Ebreak {
        /// Hart that executed `ebreak`.
        hart_id: usize,
        /// Value of register `a0` (`x10`) at halt time.
        exit_code: u64,
    },
    /// QEMU `virt` SiFive Test Finisher PASS (`0x5555` written to `0x0010_0000`).
    FinisherPass,
    /// QEMU `virt` SiFive Test Finisher FAIL (`0x3333` written to `0x0010_0000`).
    FinisherFail {
        /// Failure status code extracted from upper 16 bits (or `1` if `0`).
        code: u64,
    },
}

impl MachineExit {
    /// Returns the numeric exit code associated with this machine exit (`0` indicates success).
    #[inline]
    pub const fn exit_code(&self) -> u64 {
        match *self {
            Self::Shutdown { code } => code,
            Self::Ebreak { exit_code, .. } => exit_code,
            Self::FinisherPass => 0,
            Self::FinisherFail { code } => {
                if code == 0 {
                    1
                } else {
                    code
                }
            }
        }
    }

    /// Returns `true` if the machine exited cleanly with status `0`.
    #[inline]
    pub const fn is_success(&self) -> bool {
        !matches!(self, Self::FinisherFail { .. }) && self.exit_code() == 0
    }
}

/// Returns `true` if `eid` is one of the modern v0.2/v1.0+ extension IDs.
#[inline]
pub const fn is_modern_sbi_eid(eid: u64) -> bool {
    matches!(
        eid,
        SBI_EID_BASE
            | SBI_EID_TIME
            | SBI_EID_IPI
            | SBI_EID_RFENCE
            | SBI_EID_HSM
            | SBI_EID_SRST
            | SBI_EID_DBCN
    )
}

/// Returns `true` if `eid` is any supported Legacy v0.1 or modern v0.2/v1.0 SBI extension ID.
#[inline]
pub const fn is_supported_sbi_eid(eid: u64) -> bool {
    matches!(
        eid,
        SBI_EID_LEGACY_SET_TIMER
            | SBI_EID_LEGACY_PUTCHAR
            | SBI_EID_LEGACY_GETCHAR
            | SBI_EID_LEGACY_CLEAR_IPI
            | SBI_EID_LEGACY_SHUTDOWN
    ) || is_modern_sbi_eid(eid)
}

/// Outcome of handling an `ecall` in `SimSBI`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SbiOutcome {
    /// `ecall` was serviced by `SimSBI`; `a0`/`a1` were updated and caller should advance `pc`.
    Handled {
        /// Optional shutdown exit triggered by `shutdown` or `SRST`.
        exit: Option<MachineExit>,
    },
    /// `ecall` EID is not a recognized `SimSBI` call; caller should deliver standard RISC-V trap.
    NotHandled,
}

#[inline]
fn validate_hart_mask(hart_mask: u64, hart_mask_base: u64, num_harts: usize) -> bool {
    if hart_mask_base == u64::MAX {
        return true;
    }
    if hart_mask_base >= num_harts as u64 {
        return false;
    }
    let base = hart_mask_base as usize;
    let mut mask = hart_mask;
    while mask != 0 {
        let bit = mask.trailing_zeros() as usize;
        match base.checked_add(bit) {
            Some(target) if target < num_harts => {}
            _ => return false,
        }
        mask &= mask - 1;
    }
    true
}

/// Executes a `SimSBI` firmware call on `hart_id` (`a7 = EID`, `a6 = FID`, `a0..a2` = args).
pub fn handle_sbi_ecall(
    hart_id: usize,
    harts: &mut [HartState],
    bus: &mut SystemBus,
    decode_cache: &mut DecodeCache,
) -> SbiOutcome {
    let eid = harts[hart_id].read_gpr(17);
    let fid = harts[hart_id].read_gpr(16);
    let a0 = harts[hart_id].read_gpr(10);
    let a1 = harts[hart_id].read_gpr(11);
    let a2 = harts[hart_id].read_gpr(12);

    // 1. Legacy v0.1 Extensions (single return value in `a0`, `a1` preserved!)
    match eid {
        SBI_EID_LEGACY_SET_TIMER => {
            bus.clint.set_mtimecmp_for(hart_id, a0);
            harts[hart_id].csrs.arm_sbi_timer(a0);
            harts[hart_id].write_gpr(10, 0);
            return SbiOutcome::Handled { exit: None };
        }
        SBI_EID_LEGACY_PUTCHAR => {
            bus.uart.write_reg(0, (a0 & 0xFF) as u8);
            bus.plic.update_source(UART0_IRQ, bus.uart.has_interrupt());
            harts[hart_id].write_gpr(10, 0);
            return SbiOutcome::Handled { exit: None };
        }
        SBI_EID_LEGACY_GETCHAR => {
            let ret = if bus.uart.rx_len() > 0 {
                let ch = bus.uart.read_reg(0) as u64;
                bus.plic.update_source(UART0_IRQ, bus.uart.has_interrupt());
                ch
            } else {
                (-1i64) as u64
            };
            harts[hart_id].write_gpr(10, ret);
            return SbiOutcome::Handled { exit: None };
        }
        SBI_EID_LEGACY_CLEAR_IPI => {
            bus.clint.set_msip_for(hart_id, 0);
            harts[hart_id].csrs.set_ssip_pending(false);
            harts[hart_id].write_gpr(10, 0);
            return SbiOutcome::Handled { exit: None };
        }
        SBI_EID_LEGACY_SHUTDOWN => {
            harts[hart_id].write_gpr(10, 0);
            return SbiOutcome::Handled {
                exit: Some(MachineExit::Shutdown { code: 0 }),
            };
        }
        _ => {}
    }

    // 2. Standard SBI v0.2 / v1.0 Extensions (`a0 = error`, `a1 = value`)
    let mut pending_exit: Option<MachineExit> = None;
    let (err, val): (i64, u64) = match eid {
        SBI_EID_BASE => match fid {
            0 => (SBI_SUCCESS, SBI_SPEC_VERSION_1_0),
            1 => (SBI_SUCCESS, SIMCORE_MARCHID),
            2 => (SBI_SUCCESS, SIMCORE_MIMPID),
            3 => (
                SBI_SUCCESS,
                if is_supported_sbi_eid(a0) { 1 } else { 0 },
            ),
            4 => (SBI_SUCCESS, 0),
            5 => (SBI_SUCCESS, SIMCORE_MARCHID),
            6 => (SBI_SUCCESS, SIMCORE_MIMPID),
            _ => (SBI_ERR_NOT_SUPPORTED, 0),
        },

        SBI_EID_TIME => match fid {
            0 => {
                bus.clint.set_mtimecmp_for(hart_id, a0);
                harts[hart_id].csrs.arm_sbi_timer(a0);
                (SBI_SUCCESS, 0)
            }
            _ => (SBI_ERR_NOT_SUPPORTED, 0),
        },

        SBI_EID_IPI => match fid {
            0 => {
                let num_harts = harts.len();
                if !validate_hart_mask(a0, a1, num_harts) {
                    (SBI_ERR_INVALID_PARAM, 0)
                } else if a1 == u64::MAX {
                    // Broadcast IPI to all harts (`hart_mask_base == -1`)
                    for (target, hart) in harts.iter_mut().enumerate() {
                        bus.clint.set_msip_for(target, 1);
                        hart.csrs.set_ssip_pending(true);
                        hart.wfi = false;
                    }
                    (SBI_SUCCESS, 0)
                } else {
                    let base = a1 as usize;
                    let mut mask = a0;
                    while mask != 0 {
                        let bit = mask.trailing_zeros() as usize;
                        let target = base + bit;
                        bus.clint.set_msip_for(target, 1);
                        harts[target].csrs.set_ssip_pending(true);
                        harts[target].wfi = false;
                        mask &= mask - 1;
                    }
                    (SBI_SUCCESS, 0)
                }
            }
            _ => (SBI_ERR_NOT_SUPPORTED, 0),
        },

        SBI_EID_RFENCE => match fid {
            0 => {
                if !validate_hart_mask(a0, a1, harts.len()) {
                    (SBI_ERR_INVALID_PARAM, 0)
                } else {
                    bus.cache.flush_icache();
                    decode_cache.invalidate_all();
                    for h in harts.iter_mut() {
                        h.flush_soft_tlb();
                    }
                    (SBI_SUCCESS, 0)
                }
            }
            1..=4 => {
                if !validate_hart_mask(a0, a1, harts.len()) {
                    (SBI_ERR_INVALID_PARAM, 0)
                } else {
                    bus.cache.flush_tlb();
                    decode_cache.invalidate_all();
                    for h in harts.iter_mut() {
                        h.flush_soft_tlb();
                    }
                    (SBI_SUCCESS, 0)
                }
            }
            _ => (SBI_ERR_NOT_SUPPORTED, 0),
        },

        SBI_EID_HSM => match fid {
            // sbi_hart_start(hartid = a0, start_addr = a1, opaque = a2)
            0 => {
                let target = a0 as usize;
                if a0 >= harts.len() as u64 {
                    (SBI_ERR_INVALID_PARAM, 0)
                } else if (a1 & 1) != 0 {
                    (SBI_ERR_INVALID_ADDRESS, 0)
                } else if harts[target].started {
                    (SBI_ERR_ALREADY_AVAILABLE, 0)
                } else {
                    bus.clint.set_msip_for(target, 0);
                    bus.clint.set_mtimecmp_for(target, u64::MAX);
                    harts[target].start_hsm(a1, a2);
                    (SBI_SUCCESS, 0)
                }
            }
            // sbi_hart_stop()
            1 => {
                bus.clint.set_msip_for(hart_id, 0);
                bus.clint.set_mtimecmp_for(hart_id, u64::MAX);
                harts[hart_id].started = false;
                harts[hart_id].wfi = false;
                harts[hart_id].lr_reservation = None;
                harts[hart_id].csrs.mip_sw = 0;
                harts[hart_id].flush_soft_tlb();
                (SBI_SUCCESS, 0)
            }
            // sbi_hart_get_status(hartid = a0) -> 0=STARTED, 1=STOPPED
            2 => {
                let target = a0 as usize;
                if a0 >= harts.len() as u64 {
                    (SBI_ERR_INVALID_PARAM, 0)
                } else {
                    let status = if harts[target].started { 0 } else { 1 };
                    (SBI_SUCCESS, status)
                }
            }
            // sbi_hart_suspend(suspend_type = a0, resume_addr = a1, opaque = a2)
            3 => {
                if a0 != 0 {
                    (SBI_ERR_INVALID_PARAM, 0)
                } else {
                    harts[hart_id].wfi = true;
                    harts[hart_id].block_cursor = None;
                    (SBI_SUCCESS, 0)
                }
            }
            _ => (SBI_ERR_NOT_SUPPORTED, 0),
        },

        SBI_EID_SRST => match fid {
            // sbi_system_reset(reset_type = a0, reset_reason = a1)
            0 => {
                pending_exit = Some(MachineExit::Shutdown { code: a1 });
                (SBI_SUCCESS, 0)
            }
            _ => (SBI_ERR_NOT_SUPPORTED, 0),
        },

        SBI_EID_DBCN => match fid {
            // sbi_debug_console_write_byte(byte = a0)
            2 => {
                bus.uart.write_reg(0, (a0 & 0xFF) as u8);
                bus.plic.update_source(UART0_IRQ, bus.uart.has_interrupt());
                (SBI_SUCCESS, 0)
            }
            _ => (SBI_ERR_NOT_SUPPORTED, 0),
        },

        _ => return SbiOutcome::NotHandled,
    };

    harts[hart_id].write_gpr(10, err as u64);
    harts[hart_id].write_gpr(11, val);
    SbiOutcome::Handled { exit: pending_exit }
}
