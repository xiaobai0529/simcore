//! # `simcore-hw` — Full-System Hardware & Architecture Profiling Crate for **SimCore**
//!
//! `simcore-hw` implements the QEMU-`virt` compatible physical memory map, MMIO peripheral
//! controllers, multi-level Cache/TLB teaching profiler, and Flattened Device Tree (`.dtb`)
//! binary generator for the **SimCore** RISC-V 64-bit OS teaching & system analysis simulator
//! (zero external dependencies, pure `std` Rust).
//!
//! ## Physical Memory Map (QEMU `virt` Compatible)
//! | Base Address   | Size        | Device         | IRQ | Description                                        |
//! |----------------|-------------|----------------|-----|----------------------------------------------------|
//! | `0x0010_1000`  | `0x00_1000` | [`GoldfishRtc`]| 11  | Google Goldfish Real-Time Clock (`TIME`/`ALARM`)   |
//! | `0x0200_0000`  | `0x01_0000` | [`Clint`]      | —   | Core-Local Interrupter (`msip`, `mtimecmp`, `mtime`) |
//! | `0x0C00_0000`  | `0x40_0000` | [`Plic`]       | —   | Platform-Level Interrupt Controller (Contexts 0..15) |
//! | `0x1000_0000`  | `0x00_0100` | [`Uart16550`]  | 10  | NS16550A Serial Console (`RBR`/`THR`/`IER`/`LSR`)  |
//! | `0x1000_1000`  | `0x00_1000` | [`VirtioBlk`]  | 1   | VirtIO-MMIO v2 Block Storage (`Virtqueue` DMA)     |
//! | `0x1000_2000`  | `0x00_1000` | [`VirtioRng`]  | 2   | VirtIO-MMIO v2 Entropy / RNG (`SplitMix64` DMA)    |
//! | `0x8000_0000`  | Configurable| [`Dram`]       | —   | Cached Physical DRAM (`16 MiB` default)            |

#![forbid(unsafe_code)]

pub mod bus;
pub mod cache;
pub mod clint;
pub mod dram;
pub mod dtb;
pub mod plic;
pub mod pmp;
pub mod rtc;
pub mod uart;
pub mod virtio_blk;
pub mod virtio_rng;

use std::fmt;

/// Physical base address of the Google Goldfish Real-Time Clock (`RTC`).
pub const RTC_BASE: u64 = 0x0010_1000;
/// MMIO region size of `RTC` (`4 KiB`).
pub const RTC_SIZE: u64 = 0x0000_1000;

/// Physical base address of the Core-Local Interrupter (`CLINT`).
pub const CLINT_BASE: u64 = 0x0200_0000;
/// MMIO region size of `CLINT` (`64 KiB`).
pub const CLINT_SIZE: u64 = 0x0001_0000;

/// Physical base address of the Platform-Level Interrupt Controller (`PLIC`).
pub const PLIC_BASE: u64 = 0x0C00_0000;
/// MMIO region size of `PLIC` (`4 MiB`).
pub const PLIC_SIZE: u64 = 0x0040_0000;

/// Physical base address of the NS16550A `UART0` serial port.
pub const UART0_BASE: u64 = 0x1000_0000;
/// MMIO region size of `UART0` (`256 B`).
pub const UART0_SIZE: u64 = 0x0000_0100;

/// Physical base address of the `VIRTIO0` MMIO block device.
pub const VIRTIO0_BASE: u64 = 0x1000_1000;
/// MMIO region size of `VIRTIO0` (`4 KiB`).
pub const VIRTIO0_SIZE: u64 = 0x0000_1000;

/// Physical base address of the `VIRTIO1` MMIO hardware entropy / RNG device.
pub const VIRTIO1_BASE: u64 = 0x1000_2000;
/// MMIO region size of `VIRTIO1` (`4 KiB`).
pub const VIRTIO1_SIZE: u64 = 0x0000_1000;

/// Physical base address of main DRAM (`0x8000_0000`).
pub const DRAM_BASE: u64 = 0x8000_0000;

/// PLIC external interrupt source ID wired to `UART0`.
pub const UART0_IRQ: u32 = 10;
/// PLIC external interrupt source ID wired to `VIRTIO0` (`VirtioBlk`).
pub const VIRTIO0_IRQ: u32 = 1;
/// PLIC external interrupt source ID wired to `VIRTIO1` (`VirtioRng`).
pub const VIRTIO1_IRQ: u32 = 2;
/// PLIC external interrupt source ID wired to `RTC` (`GoldfishRtc`).
pub const RTC_IRQ: u32 = 11;

/// Classification of a physical bus transaction for permission checks and Cache profiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusAccessKind {
    /// Instruction fetch (`L1-I` -> `L2` on DRAM; disallowed on MMIO).
    Fetch,
    /// Data load (`L1-D` -> `L2` on DRAM).
    Load,
    /// Data store (`L1-D` write-allocate -> `L2` on DRAM).
    Store,
}

/// Physical bus fault returned when an address is unmapped, misaligned, or rejected by an MMIO device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusError {
    /// Physical address does not decode to any mapped DRAM or MMIO range.
    Unmapped(u64),
    /// Physical address violates natural alignment rules for the requested access width.
    Misaligned(u64),
    /// MMIO peripheral rejected the access (e.g., instruction fetch from MMIO or invalid register width).
    DeviceFault(u64),
}

impl BusError {
    /// Returns the faulting physical address carried by this error.
    #[inline]
    pub const fn addr(&self) -> u64 {
        match *self {
            Self::Unmapped(a) | Self::Misaligned(a) | Self::DeviceFault(a) => a,
        }
    }
}

impl fmt::Display for BusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Unmapped(addr) => write!(f, "unmapped physical address 0x{addr:016x}"),
            Self::Misaligned(addr) => write!(f, "misaligned physical address 0x{addr:016x}"),
            Self::DeviceFault(addr) => write!(f, "MMIO device access fault at 0x{addr:016x}"),
        }
    }
}

impl std::error::Error for BusError {}

// Re-export the complete public API from crate root
pub use bus::{IrqState, SystemBus};
pub use cache::{
    CacheConfig, CacheProfiler, CacheStats, SetAssocCache, TlbProfiler, DEFAULT_TLB_ENTRIES,
};
pub use clint::{Clint, CLINT_MSIP_OFFSET, CLINT_MTIMECMP_OFFSET, CLINT_MTIME_OFFSET, MAX_HARTS};
pub use dram::{Dram, DEFAULT_DRAM_SIZE};
pub use dtb::{
    build_virt_dtb, build_virt_dtb_smp, parse_fdt_header, validate_fdt, FdtHeader, FDT_BEGIN_NODE,
    FDT_END, FDT_END_NODE, FDT_LAST_COMP_VERSION, FDT_MAGIC, FDT_NOP, FDT_PROP, FDT_VERSION,
};
pub use plic::{
    Plic, PLIC_CONTEXT_STRIDE, PLIC_ENABLE_STRIDE, PLIC_MAX_CONTEXTS, PLIC_MAX_IRQ,
    PLIC_MCLAIM_OFFSET, PLIC_MENABLE_OFFSET, PLIC_MTHRESHOLD_OFFSET, PLIC_PENDING_OFFSET,
    PLIC_PRIORITY_OFFSET, PLIC_SCLAIM_OFFSET, PLIC_SENABLE_OFFSET, PLIC_STHRESHOLD_OFFSET,
};
pub use pmp::{
    check_pmp_access, decode_pmp_range, extract_pmp_cfg, PmpMode, PmpUnit, PMP_A_MASK, PMP_L,
    PMP_NUM_ENTRIES, PMP_R, PMP_W, PMP_X, PRIV_MACHINE,
};
pub use rtc::{
    GoldfishRtc, NS_PER_MTIME_TICK, RTC_ALARM_HIGH, RTC_ALARM_LOW, RTC_ALARM_STATUS,
    RTC_CLEAR_ALARM, RTC_CLEAR_INTERRUPT, RTC_IRQ_ENABLED, RTC_TIME_HIGH, RTC_TIME_LOW,
};
pub use uart::{
    Uart16550, IER_RX_ENABLE, IER_TX_ENABLE, IIR_NO_INT, IIR_RDI, IIR_THRI, LCR_DLAB,
    LSR_DATA_READY, LSR_THR_EMPTY,
};
pub use virtio_blk::{
    VirtioBlk, VirtioBlkReqHeader, VirtqDesc, DEFAULT_DISK_SIZE, SECTOR_SIZE, VIRTIO_BLK_S_IOERR,
    VIRTIO_BLK_S_OK, VIRTIO_BLK_S_UNSUPP, VIRTIO_BLK_T_FLUSH, VIRTIO_BLK_T_IN, VIRTIO_BLK_T_OUT,
    VIRTIO_DEV_BLK, VIRTIO_DMA_CMD, VIRTIO_DMA_PADDR_HIGH, VIRTIO_DMA_PADDR_LOW,
    VIRTIO_DMA_SECTOR_HIGH, VIRTIO_DMA_SECTOR_LOW, VIRTIO_DMA_STATUS, VIRTIO_INT_USED_RING,
    VIRTIO_MAGIC, VIRTIO_MMIO_CONFIG, VIRTIO_MMIO_CONFIG_GENERATION, VIRTIO_MMIO_DEVICE_FEATURES,
    VIRTIO_MMIO_DEVICE_FEATURES_SEL, VIRTIO_MMIO_DEVICE_ID, VIRTIO_MMIO_DRIVER_FEATURES,
    VIRTIO_MMIO_DRIVER_FEATURES_SEL, VIRTIO_MMIO_GUEST_PAGE_SIZE, VIRTIO_MMIO_INTERRUPT_ACK,
    VIRTIO_MMIO_INTERRUPT_STATUS, VIRTIO_MMIO_MAGIC_VALUE, VIRTIO_MMIO_QUEUE_ALIGN,
    VIRTIO_MMIO_QUEUE_DESC_HIGH, VIRTIO_MMIO_QUEUE_DESC_LOW, VIRTIO_MMIO_QUEUE_DEVICE_HIGH,
    VIRTIO_MMIO_QUEUE_DEVICE_LOW, VIRTIO_MMIO_QUEUE_DRIVER_HIGH, VIRTIO_MMIO_QUEUE_DRIVER_LOW,
    VIRTIO_MMIO_QUEUE_NOTIFY, VIRTIO_MMIO_QUEUE_NUM, VIRTIO_MMIO_QUEUE_NUM_MAX,
    VIRTIO_MMIO_QUEUE_PFN, VIRTIO_MMIO_QUEUE_READY, VIRTIO_MMIO_QUEUE_SEL, VIRTIO_MMIO_STATUS,
    VIRTIO_MMIO_VENDOR_ID, VIRTIO_MMIO_VERSION, VIRTIO_QUEUE_NUM_MAX, VIRTIO_STATUS_ACKNOWLEDGE,
    VIRTIO_STATUS_DRIVER, VIRTIO_STATUS_DRIVER_OK, VIRTIO_STATUS_FEATURES_OK, VIRTIO_VENDOR_ID,
    VIRTIO_VERSION, VIRTQ_DESC_F_NEXT, VIRTQ_DESC_F_WRITE,
};
pub use virtio_rng::{
    VirtioRng, DEFAULT_RNG_SEED, VIRTIO_DEV_RNG, VIRTIO_RNG_QUEUE_NUM_MAX,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dram_read_write_little_endian_and_bounds() {
        let mut dram = Dram::new(4096);
        assert_eq!(dram.size(), 4096);

        dram.write8(0, 0x78).unwrap();
        dram.write8(1, 0x56).unwrap();
        dram.write16(2, 0x1234).unwrap();
        assert_eq!(dram.read32(0).unwrap(), 0x1234_5678);

        dram.write64(16, 0xDEAD_BEEF_CAFE_BABE).unwrap();
        assert_eq!(dram.read32(16).unwrap(), 0xCAFE_BABE);
        assert_eq!(dram.read32(20).unwrap(), 0xDEAD_BEEF);
        assert_eq!(dram.read64(16).unwrap(), 0xDEAD_BEEF_CAFE_BABE);

        // Exact boundary checks
        assert!(dram.write32(4092, 0xAABB_CCDD).is_ok());
        assert_eq!(
            dram.write32(4094, 0x1122_3344),
            Err(BusError::Unmapped(DRAM_BASE + 4094))
        );
        assert_eq!(
            dram.read8(4096),
            Err(BusError::Unmapped(DRAM_BASE + 4096))
        );
    }

    #[test]
    fn test_dram_load_image_and_slice() {
        let mut dram = Dram::new(1024);
        let payload = b"SimCore RISC-V Kernel";
        dram.load_image(128, payload).unwrap();
        assert_eq!(dram.slice(128, payload.len()), Some(&payload[..]));
        assert!(dram.load_image(1020, payload).is_err());
        assert_eq!(dram.slice(1020, 8), None);
    }

    #[test]
    fn test_uart_tx_rx_dlab_and_lsr() {
        let mut uart = Uart16550::new();
        assert_eq!(uart.read_reg(5), LSR_THR_EMPTY);
        assert!(!uart.has_interrupt());

        for &b in b"Hello, SimCore!\n" {
            uart.write_reg(0, b);
        }
        assert_eq!(uart.tx_string(), "Hello, SimCore!\n");
        assert_eq!(uart.take_tx(), b"Hello, SimCore!\n");
        assert!(uart.take_tx().is_empty());
        assert_eq!(uart.tx_history(), b"Hello, SimCore!\n");

        // DLAB divisor latch access without corrupting THR/IER
        uart.write_reg(3, LCR_DLAB | 0x03);
        uart.write_reg(0, 0x06);
        uart.write_reg(1, 0x00);
        assert_eq!(uart.read_reg(0), 0x06);
        uart.write_reg(3, 0x03); // clear DLAB

        // Scratchpad register
        uart.write_reg(7, 0xA5);
        assert_eq!(uart.read_reg(7), 0xA5);
    }

    #[test]
    fn test_uart_rx_and_tx_interrupts() {
        let mut uart = Uart16550::new();
        uart.write_reg(1, IER_RX_ENABLE);
        assert!(!uart.has_interrupt());

        uart.push_rx(b"ps\n");
        assert!(uart.has_interrupt());
        assert_eq!(uart.read_reg(5) & LSR_DATA_READY, LSR_DATA_READY);
        assert_eq!(uart.read_reg(2) & 0x0F, IIR_RDI);

        assert_eq!(uart.read_reg(0), b'p');
        assert_eq!(uart.read_reg(0), b's');
        assert!(uart.has_interrupt());
        assert_eq!(uart.read_reg(0), b'\n');
        assert!(!uart.has_interrupt());
        assert_eq!(uart.read_reg(2) & 0x0F, IIR_NO_INT);

        // TX empty interrupt lifecycle
        uart.write_reg(1, IER_TX_ENABLE);
        assert!(uart.has_interrupt());
        assert_eq!(uart.read_reg(2) & 0x0F, IIR_THRI);
        // Reading IIR acknowledges THRE until next byte is transmitted
        assert!(!uart.has_interrupt());
        uart.write_reg(0, b'!');
        assert!(uart.has_interrupt());
    }

    #[test]
    fn test_clint_timer_and_software_interrupts() {
        let mut clint = Clint::new();
        assert!(!clint.timer_irq_pending());
        assert!(!clint.sw_irq_pending());
        assert_eq!(clint.mtime(), 0);
        assert_eq!(clint.mtimecmp(), u64::MAX);

        clint.write_u64(CLINT_MTIMECMP_OFFSET, 250);
        assert_eq!(clint.mtimecmp(), 250);
        clint.tick(249);
        assert!(!clint.timer_irq_pending());
        clint.tick(1);
        assert_eq!(clint.mtime(), 250);
        assert!(clint.timer_irq_pending());

        // Rearm mtimecmp in the future
        clint.write_u64(CLINT_MTIMECMP_OFFSET, 500);
        assert!(!clint.timer_irq_pending());

        // Software interrupt via msip
        clint.write_u32(CLINT_MSIP_OFFSET, 0xFFFF_FFFF);
        assert_eq!(clint.read_u32(CLINT_MSIP_OFFSET), 1);
        assert!(clint.sw_irq_pending());
        clint.write_u32(CLINT_MSIP_OFFSET, 0);
        assert!(!clint.sw_irq_pending());
    }

    #[test]
    fn test_plic_priority_threshold_and_claim_complete() {
        let mut plic = Plic::new();
        // Set priorities: VirtIO (IRQ 1) = 2, UART (IRQ 10) = 5
        plic.write_u32(4 * (VIRTIO0_IRQ as u64), 2);
        plic.write_u32(4 * (UART0_IRQ as u64), 5);

        // Enable both on Context 1 (S-mode), threshold = 1
        plic.write_u32(PLIC_SENABLE_OFFSET, (1 << VIRTIO0_IRQ) | (1 << UART0_IRQ));
        plic.write_u32(PLIC_STHRESHOLD_OFFSET, 1);

        plic.update_source(VIRTIO0_IRQ, true);
        plic.update_source(UART0_IRQ, true);
        assert!(plic.s_external_pending());
        assert!(!plic.m_external_pending());

        // Higher priority UART0 (prio 5 > 2) must be claimed first
        let claimed1 = plic.read_u32(PLIC_SCLAIM_OFFSET);
        assert_eq!(claimed1, UART0_IRQ);

        // Next claim returns VIRTIO0 (prio 2 > 1)
        let claimed2 = plic.read_u32(PLIC_SCLAIM_OFFSET);
        assert_eq!(claimed2, VIRTIO0_IRQ);

        // Both are now in-service -> no further claims until complete
        assert!(!plic.s_external_pending());
        assert_eq!(plic.read_u32(PLIC_SCLAIM_OFFSET), 0);

        // Device clears UART wire, then ISR completes UART0 -> stays deasserted
        plic.update_source(UART0_IRQ, false);
        plic.write_u32(PLIC_SCLAIM_OFFSET, UART0_IRQ);
        assert!(!plic.s_external_pending());

        // VIRTIO0 wire is STILL asserted when completed -> immediately re-latches pending!
        plic.write_u32(PLIC_SCLAIM_OFFSET, VIRTIO0_IRQ);
        assert!(plic.s_external_pending());
        plic.update_source(VIRTIO0_IRQ, false);
        assert!(!plic.s_external_pending());
    }

    #[test]
    fn test_plic_tie_breaking_lowest_irq_id_wins() {
        let mut plic = Plic::new();
        plic.write_u32(4 * 3, 4);
        plic.write_u32(4 * 9, 4);
        plic.write_u32(PLIC_MENABLE_OFFSET, (1 << 3) | (1 << 9));
        plic.update_source(9, true);
        plic.update_source(3, true);

        assert_eq!(plic.read_u32(PLIC_MCLAIM_OFFSET), 3);
        assert_eq!(plic.read_u32(PLIC_MCLAIM_OFFSET), 9);
    }

    /// Helper to program a 3-descriptor Split Virtqueue request into DRAM via SystemBus.
    #[allow(clippy::too_many_arguments)]
    fn submit_virtio_req(
        bus: &mut SystemBus,
        q_base: u64,
        req_type: u32,
        sector: u64,
        data_paddr: u64,
        data_len: u32,
        status_paddr: u64,
        avail_seq: u16,
    ) {
        let desc_table = q_base;
        let avail_ring = q_base + 0x1000;
        let used_ring = q_base + 0x2000;
        let hdr_paddr = q_base + 0x3000;

        // Configure VirtIO-MMIO v2 queue 0
        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_STATUS,
            VIRTIO_STATUS_ACKNOWLEDGE
                | VIRTIO_STATUS_DRIVER
                | VIRTIO_STATUS_FEATURES_OK
                | VIRTIO_STATUS_DRIVER_OK,
        )
        .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_SEL, 0)
            .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_NUM, 8)
            .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DESC_LOW, desc_table as u32)
            .unwrap();
        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DESC_HIGH,
            (desc_table >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DRIVER_LOW,
            avail_ring as u32,
        )
        .unwrap();
        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DRIVER_HIGH,
            (avail_ring >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DEVICE_LOW, used_ring as u32)
            .unwrap();
        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DEVICE_HIGH,
            (used_ring >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_READY, 1)
            .unwrap();

        // Write 16-byte request header
        let hdr = VirtioBlkReqHeader {
            req_type,
            reserved: 0,
            sector,
        };
        bus.dram
            .load_image((hdr_paddr - DRAM_BASE) as usize, &hdr.to_le_bytes())
            .unwrap();

        // Write 3 descriptors: [0] header -> [1] data -> [2] status
        let d0 = VirtqDesc {
            addr: hdr_paddr,
            len: 16,
            flags: VIRTQ_DESC_F_NEXT,
            next: 1,
        };
        let d1 = VirtqDesc {
            addr: data_paddr,
            len: data_len,
            flags: VIRTQ_DESC_F_NEXT
                | if req_type == VIRTIO_BLK_T_IN {
                    VIRTQ_DESC_F_WRITE
                } else {
                    0
                },
            next: 2,
        };
        let d2 = VirtqDesc {
            addr: status_paddr,
            len: 1,
            flags: VIRTQ_DESC_F_WRITE,
            next: 0,
        };
        let desc_off = (desc_table - DRAM_BASE) as usize;
        bus.dram.load_image(desc_off, &d0.to_le_bytes()).unwrap();
        bus.dram
            .load_image(desc_off + 16, &d1.to_le_bytes())
            .unwrap();
        bus.dram
            .load_image(desc_off + 32, &d2.to_le_bytes())
            .unwrap();

        // Initialise status sentinel to 0xFF
        bus.write_u8(status_paddr, 0xFF).unwrap();

        // Populate Available Ring slot & bump avail.idx
        let slot = (avail_seq % 8) as u64;
        bus.write_u16(avail_ring + 4 + slot * 2, 0).unwrap();
        bus.write_u16(avail_ring + 2, avail_seq.wrapping_add(1))
            .unwrap();

        // Notify Queue 0!
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_NOTIFY, 0)
            .unwrap();
    }

    #[test]
    fn test_virtio_mmio_identification_and_config_capacity() {
        let disk = vec![0xAB; 16 * SECTOR_SIZE];
        let mut bus = SystemBus::with_dram_and_disk(1024 * 1024, disk);

        assert_eq!(
            bus.read_u32(VIRTIO0_BASE + VIRTIO_MMIO_MAGIC_VALUE, BusAccessKind::Load)
                .unwrap(),
            VIRTIO_MAGIC
        );
        assert_eq!(
            bus.read_u32(VIRTIO0_BASE + VIRTIO_MMIO_VERSION, BusAccessKind::Load)
                .unwrap(),
            2
        );
        assert_eq!(
            bus.read_u32(VIRTIO0_BASE + VIRTIO_MMIO_DEVICE_ID, BusAccessKind::Load)
                .unwrap(),
            2
        );
        assert_eq!(
            bus.read_u32(VIRTIO0_BASE + VIRTIO_MMIO_VENDOR_ID, BusAccessKind::Load)
                .unwrap(),
            0x554d_4551
        );
        assert_eq!(
            bus.read_u32(
                VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_NUM_MAX,
                BusAccessKind::Load
            )
            .unwrap(),
            128
        );
        assert_eq!(
            bus.read_u64(VIRTIO0_BASE + VIRTIO_MMIO_CONFIG, BusAccessKind::Load)
                .unwrap(),
            16
        );
    }

    #[test]
    fn test_virtio_virtqueue_sector_read_and_write_against_dram() {
        let mut initial_disk = vec![0u8; 8 * SECTOR_SIZE];
        for i in 0..SECTOR_SIZE {
            initial_disk[2 * SECTOR_SIZE + i] = (i & 0xFF) as u8;
        }
        let mut bus = SystemBus::with_dram_and_disk(2 * 1024 * 1024, initial_disk);

        // Enable VirtIO IRQ on PLIC Context 1 (S-mode)
        bus.write_u32(PLIC_BASE + 4 * (VIRTIO0_IRQ as u64), 3)
            .unwrap();
        bus.write_u32(PLIC_BASE + PLIC_SENABLE_OFFSET, 1 << VIRTIO0_IRQ)
            .unwrap();

        let q_base = DRAM_BASE + 0x10_000;
        let read_buf = DRAM_BASE + 0x20_000;
        let status_addr = DRAM_BASE + 0x21_000;

        // 1. Read sector 2 from VirtIO disk into DRAM via Virtqueue descriptor chain
        submit_virtio_req(
            &mut bus,
            q_base,
            VIRTIO_BLK_T_IN,
            2,
            read_buf,
            SECTOR_SIZE as u32,
            status_addr,
            0,
        );

        assert_eq!(bus.read_u8(status_addr, BusAccessKind::Load).unwrap(), 0);
        for i in 0..SECTOR_SIZE {
            assert_eq!(
                bus.read_u8(read_buf + i as u64, BusAccessKind::Load)
                    .unwrap(),
                (i & 0xFF) as u8
            );
        }
        // Used ring idx advanced to 1, and PLIC S-mode external IRQ pending!
        assert_eq!(
            bus.read_u16(q_base + 0x2000 + 2, BusAccessKind::Load)
                .unwrap(),
            1
        );
        assert!(bus.irq_state().seip);

        // Claim IRQ, ack VirtIO interrupt, complete PLIC IRQ
        assert_eq!(
            bus.read_u32(PLIC_BASE + PLIC_SCLAIM_OFFSET, BusAccessKind::Load)
                .unwrap(),
            VIRTIO0_IRQ
        );
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_INTERRUPT_ACK, 1)
            .unwrap();
        bus.write_u32(PLIC_BASE + PLIC_SCLAIM_OFFSET, VIRTIO0_IRQ)
            .unwrap();
        assert!(!bus.irq_state().seip);

        // 2. Write modified 512-byte buffer from DRAM into disk sector 5 via Virtqueue
        let write_buf = DRAM_BASE + 0x30_000;
        let pattern = [0x5Au8; SECTOR_SIZE];
        bus.dram
            .load_image((write_buf - DRAM_BASE) as usize, &pattern)
            .unwrap();

        submit_virtio_req(
            &mut bus,
            q_base,
            VIRTIO_BLK_T_OUT,
            5,
            write_buf,
            SECTOR_SIZE as u32,
            status_addr,
            1,
        );

        assert_eq!(bus.read_u8(status_addr, BusAccessKind::Load).unwrap(), 0);
        assert_eq!(
            &bus.virtio_blk.disk_slice()[5 * SECTOR_SIZE..6 * SECTOR_SIZE],
            &pattern[..]
        );
        assert_eq!(
            bus.read_u16(q_base + 0x2000 + 2, BusAccessKind::Load)
                .unwrap(),
            2
        );
    }

    #[test]
    fn test_virtio_out_of_bounds_sector_returns_ioerr() {
        let disk = vec![0u8; 2 * SECTOR_SIZE];
        let mut bus = SystemBus::with_dram_and_disk(1024 * 1024, disk);
        let q_base = DRAM_BASE + 0x10_000;
        let data_buf = DRAM_BASE + 0x20_000;
        let status_addr = DRAM_BASE + 0x21_000;

        submit_virtio_req(
            &mut bus,
            q_base,
            VIRTIO_BLK_T_IN,
            99, // past end of 2-sector disk
            data_buf,
            SECTOR_SIZE as u32,
            status_addr,
            0,
        );
        assert_eq!(
            bus.read_u8(status_addr, BusAccessKind::Load).unwrap(),
            VIRTIO_BLK_S_IOERR
        );
    }

    #[test]
    fn test_virtio_direct_dma_teaching_helper() {
        let mut disk = vec![0u8; 4 * SECTOR_SIZE];
        disk[SECTOR_SIZE..2 * SECTOR_SIZE].fill(0xC3);
        let mut bus = SystemBus::with_dram_and_disk(1024 * 1024, disk);

        let target = DRAM_BASE + 0x4000;
        bus.write_u32(VIRTIO0_BASE + VIRTIO_DMA_SECTOR_LOW, 1)
            .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_DMA_PADDR_LOW, target as u32)
            .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_DMA_PADDR_HIGH, (target >> 32) as u32)
            .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_DMA_CMD, 1).unwrap();

        assert_eq!(
            bus.read_u32(VIRTIO0_BASE + VIRTIO_DMA_STATUS, BusAccessKind::Load)
                .unwrap(),
            0
        );
        assert_eq!(bus.peek_bytes(target, 8), vec![0xC3; 8]);
    }

    #[test]
    fn test_bus_alignment_unmapped_and_rvc_fetch() {
        let mut bus = SystemBus::with_dram_size(4096);

        // Unmapped address before CLINT and after DRAM
        assert_eq!(
            bus.read_u32(0x0000_1000, BusAccessKind::Load),
            Err(BusError::Unmapped(0x0000_1000))
        );
        assert_eq!(
            bus.read_u32(DRAM_BASE + 4096, BusAccessKind::Load),
            Err(BusError::Unmapped(DRAM_BASE + 4096))
        );

        // Misaligned Load/Store on DRAM
        assert_eq!(
            bus.read_u16(DRAM_BASE + 1, BusAccessKind::Load),
            Err(BusError::Misaligned(DRAM_BASE + 1))
        );
        assert_eq!(
            bus.read_u32(DRAM_BASE + 2, BusAccessKind::Load),
            Err(BusError::Misaligned(DRAM_BASE + 2))
        );
        assert_eq!(
            bus.write_u64(DRAM_BASE + 4, 0x1234),
            Err(BusError::Misaligned(DRAM_BASE + 4))
        );

        // RVC 2-byte aligned 32-bit Instruction Fetch MUST succeed on DRAM, while odd PC fails!
        bus.write_u32(DRAM_BASE, 0x3322_1100).unwrap();
        bus.write_u32(DRAM_BASE + 4, 0x7766_5544).unwrap();
        assert_eq!(
            bus.read_u32(DRAM_BASE + 2, BusAccessKind::Fetch).unwrap(),
            0x5544_3322
        );
        assert_eq!(
            bus.read_u32(DRAM_BASE + 1, BusAccessKind::Fetch),
            Err(BusError::Misaligned(DRAM_BASE + 1))
        );

        // Instruction Fetch from MMIO is rejected with DeviceFault
        assert_eq!(
            bus.read_u32(UART0_BASE, BusAccessKind::Fetch),
            Err(BusError::DeviceFault(UART0_BASE))
        );
    }

    #[test]
    fn test_bus_peek_bytes_is_side_effect_free() {
        let mut bus = SystemBus::new();
        bus.uart.write_reg(1, IER_RX_ENABLE);
        bus.uart.push_rx(b"XYZ");
        bus.write_u32(DRAM_BASE, 0xCAFE_F00D).unwrap();
        bus.cache.reset_stats();

        // Peek UART registers without popping RX FIFO
        let uart_peek = bus.peek_bytes(UART0_BASE, 8);
        assert_eq!(uart_peek[0], b'X');
        assert_eq!(uart_peek[5], LSR_THR_EMPTY | LSR_DATA_READY);
        assert_eq!(bus.uart.rx_len(), 3);

        // Peek DRAM without incrementing Cache stats
        let dram_peek = bus.peek_bytes(DRAM_BASE, 4);
        assert_eq!(dram_peek, 0xCAFE_F00D_u32.to_le_bytes());
        assert_eq!(bus.cache.l1d.stats.accesses, 0);
    }

    #[test]
    fn test_bus_tick_routes_clint_and_plic_irqs() {
        let mut bus = SystemBus::new();
        bus.write_u64(CLINT_BASE + CLINT_MTIMECMP_OFFSET, 100)
            .unwrap();
        bus.write_u32(PLIC_BASE + 4 * (UART0_IRQ as u64), 1)
            .unwrap();
        bus.write_u32(PLIC_BASE + PLIC_SENABLE_OFFSET, 1 << UART0_IRQ)
            .unwrap();
        bus.write_u8(UART0_BASE + 1, IER_RX_ENABLE).unwrap();

        let s0 = bus.tick(50);
        assert!(!s0.mtip && !s0.seip && !s0.msip && !s0.meip);

        bus.uart.push_rx(b"a");
        let s1 = bus.tick(50);
        assert!(s1.mtip);
        assert!(s1.seip);
    }

    #[test]
    fn test_cache_lru_spatial_locality_eviction_and_writeback() {
        // Tiny 1-set, 2-way, 64-byte line L1-D cache to test exact LRU eviction & writeback
        let tiny_l1 = CacheConfig::new(1, 2, 64);
        let l2_cfg = CacheConfig::new(4, 4, 64);
        let mut profiler = CacheProfiler::with_configs(tiny_l1, tiny_l1, l2_cfg, 4);

        // Store to line 0 (miss, dirty) + Load within same 64B line 0 (spatial locality hit!)
        assert!(!profiler.record_access(0x8000_0000, BusAccessKind::Store));
        assert!(profiler.record_access(0x8000_0018, BusAccessKind::Load));

        // Load line 1 (miss, fills way 1)
        assert!(!profiler.record_access(0x8000_0040, BusAccessKind::Load));

        // Touch line 0 again so line 1 becomes the LRU victim
        assert!(profiler.record_access(0x8000_0000, BusAccessKind::Load));

        // Load line 2 -> evicts clean line 1 (no writeback yet)
        assert!(!profiler.record_access(0x8000_0080, BusAccessKind::Load));
        assert_eq!(profiler.l1d.stats.evictions, 1);
        assert_eq!(profiler.l1d.stats.writebacks, 0);

        // Load line 3 -> evicts dirty line 0 (triggers dirty writeback to L2!)
        assert!(!profiler.record_access(0x8000_00C0, BusAccessKind::Load));
        assert_eq!(profiler.l1d.stats.evictions, 2);
        assert_eq!(profiler.l1d.stats.writebacks, 1);
        assert_eq!(profiler.l1d.stats.accesses, 6);
        assert_eq!(profiler.l1d.stats.hits, 2);
        assert_eq!(profiler.l1d.stats.misses, 4);
        assert!((profiler.l1d.stats.hit_rate() - (2.0 / 6.0)).abs() < 1e-9);
    }

    #[test]
    fn test_bus_dram_accesses_update_l1i_l1d_and_l2() {
        let mut bus = SystemBus::new();
        bus.write_u64(DRAM_BASE, 0x1122_3344_5566_7788).unwrap(); // L1-D miss, L2 miss
        let _ = bus.read_u64(DRAM_BASE + 8, BusAccessKind::Load).unwrap(); // Same 64B line -> L1-D hit!

        let _ = bus.read_u32(DRAM_BASE, BusAccessKind::Fetch).unwrap(); // L1-I miss, L2 HIT!
        let _ = bus.read_u32(DRAM_BASE + 4, BusAccessKind::Fetch).unwrap(); // L1-I hit!

        assert_eq!(bus.cache.l1d.stats.hits, 1);
        assert_eq!(bus.cache.l1d.stats.misses, 1);
        assert_eq!(bus.cache.l1i.stats.hits, 1);
        assert_eq!(bus.cache.l1i.stats.misses, 1);
        assert_eq!(bus.cache.l2.stats.hits, 1);
        assert_eq!(bus.cache.l2.stats.misses, 1);
    }

    #[test]
    fn test_tlb_32_entry_lru_asid_and_flush() {
        let mut profiler = CacheProfiler::new();
        assert_eq!(profiler.tlb.capacity(), 32);

        // Cold miss followed by warm hit
        assert!(!profiler.record_tlb_lookup(0x80000, 1));
        assert!(profiler.record_tlb_lookup(0x80000, 1));
        // Different ASID for same VPN is a distinct translation
        assert!(!profiler.record_tlb_lookup(0x80000, 2));

        profiler.flush_tlb();
        assert!(!profiler.record_tlb_lookup(0x80000, 1));

        // Fill all 32 entries with VPNs 100..132 under ASID 5
        profiler.flush_tlb();
        profiler.reset_stats();
        for vpn in 100..132 {
            assert!(!profiler.record_tlb_lookup(vpn, 5));
        }
        // Touch VPN 100 so VPN 101 becomes the oldest LRU entry
        assert!(profiler.record_tlb_lookup(100, 5));
        // Insert VPN 200 -> evicts VPN 101
        assert!(!profiler.record_tlb_lookup(200, 5));
        assert_eq!(profiler.tlb.stats.evictions, 1);
        assert!(profiler.record_tlb_lookup(100, 5)); // still resident
        assert!(!profiler.record_tlb_lookup(101, 5)); // was evicted
    }

    #[test]
    fn test_dtb_generator_fdt_v17_header_and_structure_validation() {
        let dtb = build_virt_dtb(DRAM_BASE, 16 * 1024 * 1024, "console=ttyS0 root=/dev/vda");
        let (hdr, paths, props) = validate_fdt(&dtb).expect("valid FDT v17 binary");

        assert_eq!(hdr.magic, 0xd00d_feed);
        assert_eq!(hdr.version, 17);
        assert_eq!(hdr.last_comp_version, 16);
        assert_eq!(hdr.totalsize as usize, dtb.len());
        assert_eq!(hdr.off_mem_rsvmap % 8, 0);

        // Verify all required QEMU-virt nodes exist
        for expected_node in [
            "/",
            "/chosen",
            "/memory@80000000",
            "/cpus",
            "/cpus/cpu@0",
            "/cpus/cpu@0/interrupt-controller",
            "/soc",
            "/soc/clint@2000000",
            "/soc/plic@c000000",
            "/soc/serial@10000000",
            "/soc/virtio_mmio@10001000",
        ] {
            assert!(
                paths.iter().any(|p| p == expected_node),
                "missing DTB node {expected_node} in {paths:?}"
            );
        }

        // Verify key ISA/MMU/bootargs properties exist
        assert!(props
            .iter()
            .any(|(n, p)| n == "/cpus/cpu@0" && p == "riscv,isa"));
        assert!(props
            .iter()
            .any(|(n, p)| n == "/cpus/cpu@0" && p == "mmu-type"));
        assert!(props
            .iter()
            .any(|(n, p)| n == "/chosen" && p == "bootargs"));
    }

    #[test]
    fn test_dtb_validator_rejects_corrupt_magic_and_truncated_blobs() {
        assert!(parse_fdt_header(&[0u8; 12]).is_err());
        let mut dtb = build_virt_dtb(DRAM_BASE, DEFAULT_DRAM_SIZE as u64, "");
        dtb[0] = 0x00;
        assert!(parse_fdt_header(&dtb).is_err());
    }

    #[test]
    fn test_bus_error_display_and_reset() {
        let e = BusError::Unmapped(0xDEAD_0000);
        assert_eq!(e.addr(), 0xDEAD_0000);
        assert!(e.to_string().contains("dead0000"));

        let mut bus = SystemBus::with_dram_size(4096);
        bus.write_u32(DRAM_BASE, 0x1234_5678).unwrap();
        bus.uart.write_reg(0, b'Q');
        bus.clint.tick(99);
        bus.reset();

        assert_eq!(bus.read_u32(DRAM_BASE, BusAccessKind::Load).unwrap(), 0);
        assert!(bus.uart.tx_history().is_empty());
        assert_eq!(bus.clint.mtime(), 0);
    }

    #[test]
    fn test_smp_clint_per_hart_ipi_and_mtimecmp() {
        let mut bus = SystemBus::new();
        // Send software IPI to Hart 3 (`CLINT_BASE + 4 * 3`)
        bus.write_u32(CLINT_BASE + 4 * 3, 1).unwrap();
        assert!(!bus.irq_state_for_hart(0).msip);
        assert!(bus.irq_state_for_hart(3).msip);

        // Program independent mtimecmp thresholds for Hart 0 (200) and Hart 2 (80)
        bus.write_u64(CLINT_BASE + CLINT_MTIMECMP_OFFSET, 200)
            .unwrap();
        bus.write_u64(CLINT_BASE + CLINT_MTIMECMP_OFFSET + 8 * 2, 80)
            .unwrap();

        let _ = bus.tick(100);
        assert!(!bus.irq_state_for_hart(0).mtip);
        assert!(bus.irq_state_for_hart(2).mtip);
    }

    #[test]
    fn test_smp_plic_multi_hart_contexts_and_bus_irq_state() {
        let mut bus = SystemBus::new();
        // Route UART0 IRQ 10 to Hart 2 S-mode (Context 2 * 2 + 1 = 5)
        let ctx5_enable = PLIC_BASE + PLIC_MENABLE_OFFSET + 5 * PLIC_ENABLE_STRIDE;
        let ctx5_claim = PLIC_BASE + PLIC_MTHRESHOLD_OFFSET + 5 * PLIC_CONTEXT_STRIDE + 4;

        bus.write_u32(PLIC_BASE + 4 * (UART0_IRQ as u64), 4)
            .unwrap();
        bus.write_u32(ctx5_enable, 1 << UART0_IRQ).unwrap();
        bus.write_u8(UART0_BASE + 1, IER_RX_ENABLE).unwrap();
        bus.uart.push_rx(b"S");

        let _ = bus.tick(1);
        assert!(!bus.irq_state_for_hart(0).seip);
        assert!(bus.irq_state_for_hart(2).seip);
        assert_eq!(
            bus.read_u32(ctx5_claim, BusAccessKind::Load).unwrap(),
            UART0_IRQ
        );
        let _ = bus.read_u8(UART0_BASE, BusAccessKind::Load).unwrap();
        bus.write_u32(ctx5_claim, UART0_IRQ).unwrap();
        assert!(!bus.irq_state_for_hart(2).seip);
    }

    #[test]
    fn test_dtb_smp_multi_hart_cpu_nodes() {
        let dtb = build_virt_dtb_smp(DRAM_BASE, 32 * 1024 * 1024, 4, "smp=4");
        let (hdr, paths, _) = validate_fdt(&dtb).expect("valid 4-hart SMP DTB");
        assert_eq!(hdr.magic, FDT_MAGIC);
        for hart in 0..4 {
            let cpu_path = format!("/cpus/cpu@{hart}");
            assert!(paths.contains(&cpu_path), "missing {cpu_path}");
        }
    }

    #[test]
    fn test_virtio_multi_descriptor_scatter_gather_and_flush() {
        let mut disk = vec![0u8; 4 * SECTOR_SIZE];
        disk[0..256].fill(0x11);
        disk[256..512].fill(0x22);
        let mut bus = SystemBus::with_dram_and_disk(1024 * 1024, disk);

        let q_base = DRAM_BASE + 0x10_000;
        let desc_table = q_base;
        let avail_ring = q_base + 0x1000;
        let used_ring = q_base + 0x2000;
        let hdr_paddr = q_base + 0x3000;
        let buf_a = DRAM_BASE + 0x4000;
        let buf_b = DRAM_BASE + 0x5000;
        let status_paddr = DRAM_BASE + 0x6000;

        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_SEL, 0)
            .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_NUM, 8)
            .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DESC_LOW, desc_table as u32)
            .unwrap();
        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DESC_HIGH,
            (desc_table >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DRIVER_LOW,
            avail_ring as u32,
        )
        .unwrap();
        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DRIVER_HIGH,
            (avail_ring >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DEVICE_LOW, used_ring as u32)
            .unwrap();
        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DEVICE_HIGH,
            (used_ring >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_READY, 1)
            .unwrap();

        // 4-descriptor scatter-gather IN request splitting 1 sector into two 256B buffers
        let hdr = VirtioBlkReqHeader {
            req_type: VIRTIO_BLK_T_IN,
            reserved: 0,
            sector: 0,
        };
        bus.dram
            .load_image((hdr_paddr - DRAM_BASE) as usize, &hdr.to_le_bytes())
            .unwrap();

        let descs = [
            VirtqDesc {
                addr: hdr_paddr,
                len: 16,
                flags: VIRTQ_DESC_F_NEXT,
                next: 1,
            },
            VirtqDesc {
                addr: buf_a,
                len: 256,
                flags: VIRTQ_DESC_F_NEXT | VIRTQ_DESC_F_WRITE,
                next: 2,
            },
            VirtqDesc {
                addr: buf_b,
                len: 256,
                flags: VIRTQ_DESC_F_NEXT | VIRTQ_DESC_F_WRITE,
                next: 3,
            },
            VirtqDesc {
                addr: status_paddr,
                len: 1,
                flags: VIRTQ_DESC_F_WRITE,
                next: 0,
            },
        ];
        let desc_off = (desc_table - DRAM_BASE) as usize;
        for (i, d) in descs.iter().enumerate() {
            bus.dram
                .load_image(desc_off + i * 16, &d.to_le_bytes())
                .unwrap();
        }
        bus.write_u8(status_paddr, 0xFF).unwrap();
        bus.write_u16(avail_ring + 4, 0).unwrap();
        bus.write_u16(avail_ring + 2, 1).unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_NOTIFY, 0)
            .unwrap();

        assert_eq!(bus.read_u8(status_paddr, BusAccessKind::Load).unwrap(), 0);
        assert_eq!(bus.peek_bytes(buf_a, 256), vec![0x11; 256]);
        assert_eq!(bus.peek_bytes(buf_b, 256), vec![0x22; 256]);

        // Writing Status = 0 resets controller registers while keeping disk intact
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_STATUS, 0).unwrap();
        assert_eq!(
            bus.read_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_READY, BusAccessKind::Load)
                .unwrap(),
            0
        );
        assert_eq!(bus.virtio_blk.disk_slice()[0], 0x11);
    }

    #[test]
    fn test_clint_split_32bit_mmio_accesses() {
        let mut bus = SystemBus::new();
        bus.write_u32(CLINT_BASE + CLINT_MTIMECMP_OFFSET, 0x89AB_CDEF)
            .unwrap();
        bus.write_u32(CLINT_BASE + CLINT_MTIMECMP_OFFSET + 4, 0x0123_4567)
            .unwrap();
        assert_eq!(bus.clint.mtimecmp(), 0x0123_4567_89AB_CDEF);
        assert_eq!(
            bus.read_u32(CLINT_BASE + CLINT_MTIMECMP_OFFSET, BusAccessKind::Load)
                .unwrap(),
            0x89AB_CDEF
        );
        assert_eq!(
            bus.read_u32(
                CLINT_BASE + CLINT_MTIMECMP_OFFSET + 4,
                BusAccessKind::Load
            )
            .unwrap(),
            0x0123_4567
        );
    }

    #[test]
    fn test_plic_irq0_hardwired_zero() {
        let mut plic = Plic::new();
        plic.write_u32(0, 7);
        plic.write_u32(PLIC_MENABLE_OFFSET, 0xFFFF_FFFF);
        plic.update_source(0, true);

        assert_eq!(plic.read_u32(0), 0);
        assert_eq!(plic.read_u32(PLIC_MENABLE_OFFSET) & 1, 0);
        assert!(!plic.m_external_pending());
    }

    #[test]
    fn test_uart_fcr_fifo_clear_and_word_mmio() {
        let mut bus = SystemBus::new();
        bus.uart.push_rx(b"stale");
        assert_eq!(bus.uart.rx_len(), 5);
        // Write FCR bit 1 (0x02) to flush RX FIFO
        bus.write_u8(UART0_BASE + 2, 0x03).unwrap();
        assert_eq!(bus.uart.rx_len(), 0);

        // 32-bit `sw` at UART0_BASE cleanly writes low byte to THR without clobbering IER/LCR
        bus.write_u32(UART0_BASE, b'K' as u32).unwrap();
        assert_eq!(bus.uart.tx_string(), "K");
    }

    #[test]
    fn test_tlb_selective_flush_by_vpn_and_asid() {
        let mut profiler = CacheProfiler::new();
        assert!(!profiler.record_tlb_lookup(0x10, 1));
        assert!(!profiler.record_tlb_lookup(0x20, 1));
        assert!(!profiler.record_tlb_lookup(0x10, 2));

        // Flush only VPN 0x10 in ASID 1
        profiler.tlb.flush_selective(Some(0x10), Some(1));
        assert!(!profiler.record_tlb_lookup(0x10, 1)); // flushed -> miss
        assert!(profiler.record_tlb_lookup(0x20, 1)); // untouched -> hit
        assert!(profiler.record_tlb_lookup(0x10, 2)); // different ASID -> hit
    }

    #[test]
    fn test_goldfish_rtc_deterministic_time_latching_and_epoch() {
        let mut bus = SystemBus::new();
        // Set epoch just below a 32-bit boundary: 0x0000_0001_FFFF_FF00 (256 ns before rollover)
        let epoch = 0x0000_0001_FFFF_FF00_u64;
        bus.rtc.set_epoch_ns(epoch);

        // Read TIME_LOW at mtime = 0 -> latches TIME_HIGH = 1
        let low0 = bus
            .read_u32(RTC_BASE + RTC_TIME_LOW, BusAccessKind::Load)
            .unwrap();
        assert_eq!(low0, 0xFFFF_FF00);

        // Advance mtime by 10 ticks (+1000 ns) so live clock crosses into high word = 2,
        // yet reading TIME_HIGH MUST still return the latched value `1` from the prior TIME_LOW read!
        let _ = bus.tick(10);
        let latched_high = bus
            .read_u32(RTC_BASE + RTC_TIME_HIGH, BusAccessKind::Load)
            .unwrap();
        assert_eq!(latched_high, 1);

        // Now read TIME_LOW + TIME_HIGH fresh at mtime = 10 -> epoch + 1000 ns
        let expected = epoch + 1000;
        let low1 = bus
            .read_u32(RTC_BASE + RTC_TIME_LOW, BusAccessKind::Load)
            .unwrap();
        let high1 = bus
            .read_u32(RTC_BASE + RTC_TIME_HIGH, BusAccessKind::Load)
            .unwrap();
        assert_eq!(((high1 as u64) << 32) | (low1 as u64), expected);

        // 64-bit atomic read & write at RTC_BASE
        bus.write_u64(RTC_BASE + RTC_TIME_LOW, 0x0000_0005_0000_1234)
            .unwrap();
        assert_eq!(
            bus.read_u64(RTC_BASE + RTC_TIME_LOW, BusAccessKind::Load)
                .unwrap(),
            0x0000_0005_0000_1234
        );
    }

    #[test]
    fn test_goldfish_rtc_alarm_plic_irq11_and_clear_registers() {
        let mut bus = SystemBus::new();
        bus.rtc.set_epoch_ns(1_000_000);

        // Enable RTC_IRQ (11) on PLIC Context 1 (S-mode)
        bus.write_u32(PLIC_BASE + 4 * (RTC_IRQ as u64), 4).unwrap();
        bus.write_u32(PLIC_BASE + PLIC_SENABLE_OFFSET, 1 << RTC_IRQ)
            .unwrap();

        // Enable RTC interrupt generation & arm alarm for epoch + 5000 ns (mtime = 50)
        bus.write_u32(RTC_BASE + RTC_IRQ_ENABLED, 1).unwrap();
        let target_alarm = 1_000_000_u64 + 5_000;
        bus.write_u32(RTC_BASE + RTC_ALARM_HIGH, (target_alarm >> 32) as u32)
            .unwrap();
        bus.write_u32(RTC_BASE + RTC_ALARM_LOW, target_alarm as u32)
            .unwrap();

        assert_eq!(
            bus.read_u32(RTC_BASE + RTC_ALARM_STATUS, BusAccessKind::Load)
                .unwrap(),
            1
        );
        assert!(!bus.tick(49).seip);
        assert_eq!(
            bus.read_u32(RTC_BASE + RTC_ALARM_STATUS, BusAccessKind::Load)
                .unwrap(),
            1
        );

        // At mtime = 50 (now_ns == target_alarm), alarm fires and asserts PLIC IRQ 11!
        assert!(bus.tick(1).seip);
        assert_eq!(
            bus.read_u32(RTC_BASE + RTC_ALARM_STATUS, BusAccessKind::Load)
                .unwrap(),
            0
        );
        assert_eq!(
            bus.read_u32(PLIC_BASE + PLIC_SCLAIM_OFFSET, BusAccessKind::Load)
                .unwrap(),
            RTC_IRQ
        );

        // Clear interrupt on RTC and complete PLIC claim
        bus.write_u32(RTC_BASE + RTC_CLEAR_INTERRUPT, 1).unwrap();
        bus.write_u32(PLIC_BASE + PLIC_SCLAIM_OFFSET, RTC_IRQ)
            .unwrap();
        assert!(!bus.irq_state().seip);

        // Verify CLEAR_ALARM cancels an armed alarm before expiration
        let next_alarm = 1_000_000_u64 + 20_000;
        bus.write_u64(RTC_BASE + RTC_ALARM_LOW, next_alarm).unwrap();
        assert_eq!(
            bus.read_u32(RTC_BASE + RTC_ALARM_STATUS, BusAccessKind::Load)
                .unwrap(),
            1
        );
        bus.write_u32(RTC_BASE + RTC_CLEAR_ALARM, 1).unwrap();
        assert_eq!(
            bus.read_u32(RTC_BASE + RTC_ALARM_STATUS, BusAccessKind::Load)
                .unwrap(),
            0
        );
        assert!(!bus.tick(500).seip);
    }

    #[test]
    fn test_dtb_includes_goldfish_rtc_node() {
        let dtb = build_virt_dtb(DRAM_BASE, DEFAULT_DRAM_SIZE as u64, "quiet");
        let (_, paths, props) = validate_fdt(&dtb).expect("valid DTB with Goldfish RTC");
        assert!(
            paths.iter().any(|p| p == "/soc/rtc@101000"),
            "missing /soc/rtc@101000 in {paths:?}"
        );
        assert!(props
            .iter()
            .any(|(n, p)| n == "/soc/rtc@101000" && p == "compatible"));
        assert!(props
            .iter()
            .any(|(n, p)| n == "/soc/rtc@101000" && p == "interrupts"));
    }

    #[test]
    fn test_pmp_off_tor_na4_napot_modes_and_permissions() {
        let mut pmpaddr = [0u64; 16];

        // 1. All OFF (0): M-mode (3) succeeds, S-mode (1) and U-mode (0) fail
        assert!(check_pmp_access(
            0,
            0,
            &pmpaddr,
            DRAM_BASE,
            4,
            3,
            BusAccessKind::Load
        ));
        assert!(!check_pmp_access(
            0,
            0,
            &pmpaddr,
            DRAM_BASE,
            4,
            1,
            BusAccessKind::Load
        ));
        assert!(!check_pmp_access(
            0,
            0,
            &pmpaddr,
            DRAM_BASE,
            4,
            0,
            BusAccessKind::Fetch
        ));

        // 2. TOR (A=1): Entry 0 = OFF (base pmpaddr[0] = 0x8000_1000 >> 2),
        // Entry 1 = TOR | R | X (`(1 << 3) | 0x05 = 0x0D`) up to 0x8000_2000 >> 2
        pmpaddr[0] = 0x8000_1000 >> 2;
        pmpaddr[1] = 0x8000_2000 >> 2;
        let pmpcfg0_tor = 0x0Du64 << 8;
        assert!(check_pmp_access(
            pmpcfg0_tor,
            0,
            &pmpaddr,
            0x8000_1000,
            4,
            1,
            BusAccessKind::Load
        ));
        assert!(check_pmp_access(
            pmpcfg0_tor,
            0,
            &pmpaddr,
            0x8000_1FFC,
            4,
            1,
            BusAccessKind::Fetch
        ));
        // Write denied (W=0), and below base denied
        assert!(!check_pmp_access(
            pmpcfg0_tor,
            0,
            &pmpaddr,
            0x8000_1000,
            4,
            1,
            BusAccessKind::Store
        ));
        assert!(!check_pmp_access(
            pmpcfg0_tor,
            0,
            &pmpaddr,
            0x8000_0FFC,
            4,
            1,
            BusAccessKind::Load
        ));

        // 3. NA4 (A=2): 4-byte window at 0x1000_0000 with R|W (`(2 << 3) | 0x03 = 0x13`)
        pmpaddr[0] = 0x1000_0000 >> 2;
        let pmpcfg0_na4 = 0x13u64;
        assert!(check_pmp_access(
            pmpcfg0_na4,
            0,
            &pmpaddr,
            0x1000_0000,
            4,
            0,
            BusAccessKind::Store
        ));
        // 8-byte access straddles NA4 boundary -> must fail!
        assert!(!check_pmp_access(
            pmpcfg0_na4,
            0,
            &pmpaddr,
            0x1000_0000,
            8,
            0,
            BusAccessKind::Load
        ));

        // 4. NAPOT (A=3) in entry 10 (`pmpcfg2`): 4 KiB page at 0x8001_0000 -> `(base >> 2) | 0x1FF`
        pmpaddr = [0u64; 16];
        pmpaddr[10] = (0x8001_0000 >> 2) | 0x1FF;
        let pmpcfg2_napot = ((0x18 | PMP_R | PMP_W | PMP_X) as u64) << ((10 - 8) * 8);
        assert!(check_pmp_access(
            0,
            pmpcfg2_napot,
            &pmpaddr,
            0x8001_0FF8,
            8,
            1,
            BusAccessKind::Store
        ));
        // Straddling end of 4 KiB page fails
        assert!(!check_pmp_access(
            0,
            pmpcfg2_napot,
            &pmpaddr,
            0x8001_0FFC,
            8,
            1,
            BusAccessKind::Load
        ));
    }

    #[test]
    fn test_pmp_m_mode_bypass_vs_lock_bit_and_priority() {
        let mut unit = PmpUnit::new();
        // Entry 0: 4 KiB guard page at 0x8000_4000 with R-only, UNLOCKED (`0x18 | PMP_R`)
        // Entry 1: Full-space NAPOT (`u64::MAX`) with R|W|X (`0x1F`)
        unit.write_pmpaddr(0, (0x8000_4000 >> 2) | 0x1FF);
        unit.write_pmpaddr(1, u64::MAX);
        unit.write_pmpcfg0(((0x1Fu64) << 8) | (0x18 | PMP_R as u64));

        // S-mode cannot write guard page (entry 0 wins priority over entry 1!), but CAN write elsewhere
        assert!(!unit.check(0x8000_4000, 4, 1, BusAccessKind::Store));
        assert!(unit.check(0x8000_8000, 4, 1, BusAccessKind::Store));

        // M-mode bypasses unlocked entry 0 -> write succeeds!
        assert!(unit.check(0x8000_4000, 4, 3, BusAccessKind::Store));

        // Now LOCK entry 0 (`PMP_L | 0x18 | PMP_R`) -> M-mode Store/Fetch MUST now fault!
        unit.write_pmpcfg0(((0x1Fu64) << 8) | ((PMP_L | 0x18 | PMP_R) as u64));
        assert!(unit.entry_locked(0));
        assert!(unit.check(0x8000_4000, 4, 3, BusAccessKind::Load));
        assert!(!unit.check(0x8000_4000, 4, 3, BusAccessKind::Store));
        assert!(!unit.check(0x8000_4000, 4, 3, BusAccessKind::Fetch));

        // Attempting to overwrite locked entry 0's cfg or pmpaddr is ignored until hardware reset
        unit.write_pmpcfg0(0x1F);
        unit.write_pmpaddr(0, 0);
        assert!(!unit.check(0x8000_4000, 4, 3, BusAccessKind::Store));
    }

    #[test]
    fn test_virtio_rng_mmio_header_and_deterministic_config_entropy() {
        let mut bus = SystemBus::new();
        assert_eq!(bus.virtio_rng.seed(), DEFAULT_RNG_SEED);
        assert_eq!(DEFAULT_RNG_SEED, 0x5349_4D43_4F52_4531);
        assert_eq!(bus.virtio_rng.bytes_generated(), 0);

        assert_eq!(
            bus.read_u32(VIRTIO1_BASE + VIRTIO_MMIO_MAGIC_VALUE, BusAccessKind::Load)
                .unwrap(),
            VIRTIO_MAGIC
        );
        assert_eq!(
            bus.read_u32(VIRTIO1_BASE + VIRTIO_MMIO_VERSION, BusAccessKind::Load)
                .unwrap(),
            2
        );
        assert_eq!(
            bus.read_u32(VIRTIO1_BASE + VIRTIO_MMIO_DEVICE_ID, BusAccessKind::Load)
                .unwrap(),
            VIRTIO_DEV_RNG
        );
        assert_eq!(
            bus.read_u32(VIRTIO1_BASE + VIRTIO_MMIO_VENDOR_ID, BusAccessKind::Load)
                .unwrap(),
            VIRTIO_VENDOR_ID
        );
        assert_eq!(
            bus.read_u32(
                VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_NUM_MAX,
                BusAccessKind::Load
            )
            .unwrap(),
            64
        );
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_SEL, 1)
            .unwrap();
        assert_eq!(
            bus.read_u32(
                VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_NUM_MAX,
                BusAccessKind::Load
            )
            .unwrap(),
            0
        );
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_SEL, 0)
            .unwrap();

        // Side-effect-free peek at +0x100 must NOT advance PRNG or bytes_generated
        let peeked = bus.peek_bytes(VIRTIO1_BASE + VIRTIO_MMIO_CONFIG, 8);
        assert_eq!(bus.virtio_rng.bytes_generated(), 0);

        // Direct read from +0x100 Config space produces exact SplitMix64 stream
        let w0 = bus
            .read_u32(VIRTIO1_BASE + VIRTIO_MMIO_CONFIG, BusAccessKind::Load)
            .unwrap();
        let w1 = bus
            .read_u32(VIRTIO1_BASE + VIRTIO_MMIO_CONFIG + 4, BusAccessKind::Load)
            .unwrap();
        assert_ne!(w0, w1);
        assert_eq!(bus.virtio_rng.bytes_generated(), 8);

        let mut combined = [0u8; 8];
        combined[0..4].copy_from_slice(&w0.to_le_bytes());
        combined[4..8].copy_from_slice(&w1.to_le_bytes());
        assert_eq!(&peeked[..], &combined[..]);

        // Reset restores deterministic stream to byte 0 (DiffTest / Time-Travel determinism)
        bus.reset();
        assert_eq!(bus.virtio_rng.bytes_generated(), 0);
        let q0 = bus
            .read_u64(VIRTIO1_BASE + VIRTIO_MMIO_CONFIG, BusAccessKind::Load)
            .unwrap();
        assert_eq!(q0.to_le_bytes(), combined);
    }

    #[test]
    fn test_virtio_rng_virtqueue_dma_chained_buffers_and_plic_irq2() {
        let mut bus = SystemBus::new();
        bus.virtio_rng.set_seed(0xCAFE_BABE_1234_5678);
        let mut ref_rng = VirtioRng::with_seed(0xCAFE_BABE_1234_5678);

        // Route VIRTIO1_IRQ (2) to PLIC Context 1 (S-mode)
        bus.write_u32(PLIC_BASE + 4 * (VIRTIO1_IRQ as u64), 4)
            .unwrap();
        bus.write_u32(PLIC_BASE + PLIC_SENABLE_OFFSET, 1 << VIRTIO1_IRQ)
            .unwrap();

        let q_base = DRAM_BASE + 0x40_000;
        let desc_table = q_base;
        let avail_ring = q_base + 0x1000;
        let used_ring = q_base + 0x2000;
        let buf0 = DRAM_BASE + 0x50_000;
        let buf1_a = DRAM_BASE + 0x51_000;
        let buf1_b = DRAM_BASE + 0x52_000;

        bus.write_u32(
            VIRTIO1_BASE + VIRTIO_MMIO_STATUS,
            VIRTIO_STATUS_ACKNOWLEDGE
                | VIRTIO_STATUS_DRIVER
                | VIRTIO_STATUS_FEATURES_OK
                | VIRTIO_STATUS_DRIVER_OK,
        )
        .unwrap();
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_SEL, 0)
            .unwrap();
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_NUM, 8)
            .unwrap();
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_DESC_LOW, desc_table as u32)
            .unwrap();
        bus.write_u32(
            VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_DESC_HIGH,
            (desc_table >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(
            VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_DRIVER_LOW,
            avail_ring as u32,
        )
        .unwrap();
        bus.write_u32(
            VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_DRIVER_HIGH,
            (avail_ring >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_DEVICE_LOW, used_ring as u32)
            .unwrap();
        bus.write_u32(
            VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_DEVICE_HIGH,
            (used_ring >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_READY, 1)
            .unwrap();

        // Request 0: single 32-byte writable descriptor [0]
        // Request 1: chained 16B + 24B writable descriptors [1 -> 2]
        let descs = [
            VirtqDesc {
                addr: buf0,
                len: 32,
                flags: VIRTQ_DESC_F_WRITE,
                next: 0,
            },
            VirtqDesc {
                addr: buf1_a,
                len: 16,
                flags: VIRTQ_DESC_F_WRITE | VIRTQ_DESC_F_NEXT,
                next: 2,
            },
            VirtqDesc {
                addr: buf1_b,
                len: 24,
                flags: VIRTQ_DESC_F_WRITE,
                next: 0,
            },
        ];
        let desc_off = (desc_table - DRAM_BASE) as usize;
        for (i, d) in descs.iter().enumerate() {
            bus.dram
                .load_image(desc_off + i * 16, &d.to_le_bytes())
                .unwrap();
        }

        // Submit both heads (0 and 1) into avail ring and notify Queue 0
        bus.write_u16(avail_ring + 4, 0).unwrap();
        bus.write_u16(avail_ring + 6, 1).unwrap();
        bus.write_u16(avail_ring + 2, 2).unwrap();
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_NOTIFY, 0)
            .unwrap();

        assert_eq!(bus.virtio_rng.bytes_generated(), 72);
        assert_eq!(bus.virtio_rng.requests_processed(), 2);
        assert_eq!(bus.read_u16(used_ring + 2, BusAccessKind::Load).unwrap(), 2);
        // Used elem 0: id=0, len=32; Used elem 1: id=1, len=40
        assert_eq!(bus.read_u32(used_ring + 4, BusAccessKind::Load).unwrap(), 0);
        assert_eq!(
            bus.read_u32(used_ring + 8, BusAccessKind::Load).unwrap(),
            32
        );
        assert_eq!(
            bus.read_u32(used_ring + 12, BusAccessKind::Load).unwrap(),
            1
        );
        assert_eq!(
            bus.read_u32(used_ring + 16, BusAccessKind::Load).unwrap(),
            40
        );

        // Verify exact byte-for-byte match against reference SplitMix64 stream
        let mut expected = [0u8; 72];
        ref_rng.fill_entropy(&mut expected);
        assert_eq!(bus.peek_bytes(buf0, 32), &expected[0..32]);
        assert_eq!(bus.peek_bytes(buf1_a, 16), &expected[32..48]);
        assert_eq!(bus.peek_bytes(buf1_b, 24), &expected[48..72]);

        // Verify PLIC IRQ 2 assertion, claim, InterruptAck, and complete
        assert!(bus.irq_state().seip);
        assert_eq!(
            bus.read_u32(PLIC_BASE + PLIC_SCLAIM_OFFSET, BusAccessKind::Load)
                .unwrap(),
            VIRTIO1_IRQ
        );
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_INTERRUPT_ACK, 1)
            .unwrap();
        bus.write_u32(PLIC_BASE + PLIC_SCLAIM_OFFSET, VIRTIO1_IRQ)
            .unwrap();
        assert!(!bus.irq_state().seip);
    }

    #[test]
    fn test_dtb_includes_virtio1_rng_node() {
        let dtb = build_virt_dtb(DRAM_BASE, DEFAULT_DRAM_SIZE as u64, "");
        let (_, paths, props) = validate_fdt(&dtb).expect("valid DTB with VirtIO1 RNG");
        assert!(
            paths.iter().any(|p| p == "/soc/virtio_mmio@10002000"),
            "missing /soc/virtio_mmio@10002000 in {paths:?}"
        );
        assert!(props
            .iter()
            .any(|(n, p)| n == "/soc/virtio_mmio@10002000" && p == "compatible"));
        assert!(props
            .iter()
            .any(|(n, p)| n == "/soc/virtio_mmio@10002000" && p == "interrupts"));
    }

    #[test]
    fn test_pmp_unlocked_m_mode_straddling_access_rejected() {
        let mut pmpaddr = [0u64; 16];
        // Entry 0: 4 KiB NAPOT at 0x8000_0000..0x8000_1000, R|W|X, UNLOCKED (`L = 0`)
        pmpaddr[0] = (0x8000_0000 >> 2) | 0x1FF;
        let pmpcfg0 = (0x18 | PMP_R | PMP_W | PMP_X) as u64;

        // Fully contained 8-byte access in M-mode (`priv_mode = 3`) succeeds
        assert!(check_pmp_access(
            pmpcfg0,
            0,
            &pmpaddr,
            0x8000_0FF8,
            8,
            3,
            BusAccessKind::Load
        ));
        // Straddling 8-byte access across 0x8000_1000 MUST fail even in unlocked M-mode (§3.7.1)!
        assert!(!check_pmp_access(
            pmpcfg0,
            0,
            &pmpaddr,
            0x8000_0FFC,
            8,
            3,
            BusAccessKind::Load
        ));
    }

    #[test]
    fn test_goldfish_rtc_alarm_high_staging_avoids_torn_spurious_irq() {
        let mut bus = SystemBus::new();
        // Start wall clock at high=2, low=0x8000_0000 (`now_ns = 0x0000_0002_8000_0000`)
        let epoch = 0x0000_0002_8000_0000_u64;
        bus.rtc.set_epoch_ns(epoch);
        bus.write_u32(PLIC_BASE + 4 * (RTC_IRQ as u64), 4).unwrap();
        bus.write_u32(PLIC_BASE + PLIC_SENABLE_OFFSET, 1 << RTC_IRQ)
            .unwrap();
        bus.write_u32(RTC_BASE + RTC_IRQ_ENABLED, 1).unwrap();

        // Arm initial alarm well in the future: high=3, low=0xFFFF_0000
        bus.write_u32(RTC_BASE + RTC_ALARM_HIGH, 3).unwrap();
        bus.write_u32(RTC_BASE + RTC_ALARM_LOW, 0xFFFF_0000)
            .unwrap();
        assert!(!bus.tick(1).seip);

        // Reprogram active alarm to high=2, low=0x9000_0000 (still in the future vs 0x2_8000_0064!).
        // If writing ALARM_HIGH=2 mutated live alarm_ns before ALARM_LOW was written, Wait:
        // test the exact opposite torn hazard: initial alarm at high=3, low=0x0000_1000,
        // reprogrammed to high=2, low=0x9000_0000! Torn `(2 << 32) | 0x0000_1000 < now_ns` would fire!
        bus.write_u32(RTC_BASE + RTC_ALARM_HIGH, 3).unwrap();
        bus.write_u32(RTC_BASE + RTC_ALARM_LOW, 0x0000_1000)
            .unwrap();
        assert!(!bus.tick(1).seip);

        // Step 1 of two-store reprogram: write new ALARM_HIGH = 2 (while old low was 0x0000_1000)
        bus.write_u32(RTC_BASE + RTC_ALARM_HIGH, 2).unwrap();
        // Tick between the two 32-bit stores MUST NOT spuriously fire on torn 0x2_0000_1000!
        assert!(!bus.tick(1).seip);
        assert!(bus.rtc.alarm_running());

        // Step 2: write new ALARM_LOW = 0x8000_03E8 (epoch + 1000 ns = mtime 10)
        bus.write_u32(RTC_BASE + RTC_ALARM_LOW, 0x8000_03E8)
            .unwrap();
        assert_eq!(bus.rtc.alarm_ns(), 0x0000_0002_8000_03E8);
        assert!(!bus.tick(6).seip); // mtime = 9 -> 900 ns < 1000 ns
        assert!(bus.tick(1).seip); // mtime = 10 -> 1000 ns == alarm_ns -> fires cleanly!
    }

    #[test]
    fn test_dtb_advertises_rva23_b_zicond_sstc_isa_string() {
        let dtb = build_virt_dtb(DRAM_BASE, DEFAULT_DRAM_SIZE as u64, "");
        let needle = b"rv64imac_zba_zbb_zbs_zicond_zicsr_zifencei_sstc\0";
        assert!(
            dtb.windows(needle.len()).any(|w| w == needle),
            "DTB missing full RVA23/B/Zicond/Sstc riscv,isa string"
        );
    }

    #[test]
    fn test_virtio_blk_and_rng_reject_cyclic_descriptor_chains() {
        let initial_disk = vec![0xAAu8; 4 * SECTOR_SIZE];
        let mut bus = SystemBus::with_dram_and_disk(1024 * 1024, initial_disk);

        // Configure VirtIO-Blk queue 0
        let q_base = DRAM_BASE + 0x10_000;
        let desc_table = q_base;
        let avail_ring = q_base + 0x1000;
        let used_ring = q_base + 0x2000;

        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_STATUS,
            VIRTIO_STATUS_ACKNOWLEDGE
                | VIRTIO_STATUS_DRIVER
                | VIRTIO_STATUS_FEATURES_OK
                | VIRTIO_STATUS_DRIVER_OK,
        )
        .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_SEL, 0)
            .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_NUM, 8)
            .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DESC_LOW, desc_table as u32)
            .unwrap();
        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DESC_HIGH,
            (desc_table >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DRIVER_LOW,
            avail_ring as u32,
        )
        .unwrap();
        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DRIVER_HIGH,
            (avail_ring >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DEVICE_LOW, used_ring as u32)
            .unwrap();
        bus.write_u32(
            VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_DEVICE_HIGH,
            (used_ring >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_READY, 1)
            .unwrap();

        // 1. 2-node descriptor cycle (0 -> 1 -> 0) must be rejected without Used Ring update
        let cyc0 = VirtqDesc {
            addr: DRAM_BASE + 0x20_000,
            len: 16,
            flags: VIRTQ_DESC_F_NEXT,
            next: 1,
        };
        let cyc1 = VirtqDesc {
            addr: DRAM_BASE + 0x21_000,
            len: 1,
            flags: VIRTQ_DESC_F_WRITE | VIRTQ_DESC_F_NEXT,
            next: 0,
        };
        let desc_off = (desc_table - DRAM_BASE) as usize;
        bus.dram.load_image(desc_off, &cyc0.to_le_bytes()).unwrap();
        bus.dram
            .load_image(desc_off + 16, &cyc1.to_le_bytes())
            .unwrap();

        bus.write_u16(avail_ring + 4, 0).unwrap();
        bus.write_u16(avail_ring + 2, 1).unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_NOTIFY, 0)
            .unwrap();

        assert_eq!(bus.virtio_blk.requests_processed(), 0);
        assert_eq!(bus.read_u16(used_ring + 2, BusAccessKind::Load).unwrap(), 0);
        assert!(!bus.virtio_blk.has_interrupt());

        // 2. VIRTIO_BLK_T_OUT with VIRTQ_DESC_F_WRITE on data buffer must fail with IOERR
        let write_buf = DRAM_BASE + 0x30_000;
        let status_addr = DRAM_BASE + 0x31_000;
        let hdr_paddr = q_base + 0x3000;
        bus.dram
            .load_image((write_buf - DRAM_BASE) as usize, &[0x5Au8; SECTOR_SIZE])
            .unwrap();
        let hdr = VirtioBlkReqHeader {
            req_type: VIRTIO_BLK_T_OUT,
            reserved: 0,
            sector: 1,
        };
        bus.dram
            .load_image((hdr_paddr - DRAM_BASE) as usize, &hdr.to_le_bytes())
            .unwrap();

        let d0 = VirtqDesc {
            addr: hdr_paddr,
            len: 16,
            flags: VIRTQ_DESC_F_NEXT,
            next: 1,
        };
        let d1 = VirtqDesc {
            addr: write_buf,
            len: SECTOR_SIZE as u32,
            flags: VIRTQ_DESC_F_NEXT | VIRTQ_DESC_F_WRITE,
            next: 2,
        };
        let d2 = VirtqDesc {
            addr: status_addr,
            len: 1,
            flags: VIRTQ_DESC_F_WRITE,
            next: 0,
        };
        bus.dram.load_image(desc_off, &d0.to_le_bytes()).unwrap();
        bus.dram
            .load_image(desc_off + 16, &d1.to_le_bytes())
            .unwrap();
        bus.dram
            .load_image(desc_off + 32, &d2.to_le_bytes())
            .unwrap();
        bus.write_u8(status_addr, 0xFF).unwrap();
        bus.write_u16(avail_ring + 6, 0).unwrap();
        bus.write_u16(avail_ring + 2, 2).unwrap();
        bus.write_u32(VIRTIO0_BASE + VIRTIO_MMIO_QUEUE_NOTIFY, 0)
            .unwrap();

        assert_eq!(
            bus.read_u8(status_addr, BusAccessKind::Load).unwrap(),
            VIRTIO_BLK_S_IOERR
        );
        assert!(bus.virtio_blk.disk_slice()[SECTOR_SIZE..2 * SECTOR_SIZE]
            .iter()
            .all(|&b| b == 0xAA));

        // 3. VirtIO-RNG self-loop descriptor (0 -> 0) must be rejected cleanly
        let rng_q = DRAM_BASE + 0x40_000;
        let rng_desc = rng_q;
        let rng_avail = rng_q + 0x1000;
        let rng_used = rng_q + 0x2000;
        bus.write_u32(
            VIRTIO1_BASE + VIRTIO_MMIO_STATUS,
            VIRTIO_STATUS_ACKNOWLEDGE
                | VIRTIO_STATUS_DRIVER
                | VIRTIO_STATUS_FEATURES_OK
                | VIRTIO_STATUS_DRIVER_OK,
        )
        .unwrap();
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_SEL, 0)
            .unwrap();
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_NUM, 8)
            .unwrap();
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_DESC_LOW, rng_desc as u32)
            .unwrap();
        bus.write_u32(
            VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_DESC_HIGH,
            (rng_desc >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(
            VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_DRIVER_LOW,
            rng_avail as u32,
        )
        .unwrap();
        bus.write_u32(
            VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_DRIVER_HIGH,
            (rng_avail >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(
            VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_DEVICE_LOW,
            rng_used as u32,
        )
        .unwrap();
        bus.write_u32(
            VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_DEVICE_HIGH,
            (rng_used >> 32) as u32,
        )
        .unwrap();
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_READY, 1)
            .unwrap();

        let self_loop = VirtqDesc {
            addr: DRAM_BASE + 0x50_000,
            len: 32,
            flags: VIRTQ_DESC_F_WRITE | VIRTQ_DESC_F_NEXT,
            next: 0,
        };
        bus.dram
            .load_image((rng_desc - DRAM_BASE) as usize, &self_loop.to_le_bytes())
            .unwrap();
        bus.write_u16(rng_avail + 4, 0).unwrap();
        bus.write_u16(rng_avail + 2, 1).unwrap();
        bus.write_u32(VIRTIO1_BASE + VIRTIO_MMIO_QUEUE_NOTIFY, 0)
            .unwrap();

        assert_eq!(bus.virtio_rng.requests_processed(), 0);
        assert_eq!(bus.virtio_rng.bytes_generated(), 0);
        assert!(!bus.virtio_rng.has_interrupt());
    }

    #[test]
    fn test_goldfish_rtc_time_write_clears_stale_latch() {
        let mut rtc = GoldfishRtc::new();
        rtc.set_epoch_ns(0x0000_0001_0000_0000);

        // Reading TIME_LOW latches high word = 1
        assert_eq!(rtc.read_u32(RTC_TIME_LOW, 0), 0);
        assert_eq!(rtc.read_u32(RTC_TIME_HIGH, 0), 1);

        // Updating clock via TIME_HIGH + TIME_LOW must invalidate the previous latch
        rtc.write_u32(RTC_TIME_HIGH, 5, 0);
        rtc.write_u32(RTC_TIME_LOW, 0x1234_5678, 0);
        assert_eq!(rtc.read_u32(RTC_TIME_HIGH, 0), 5);
        assert_eq!(rtc.read_u32(RTC_TIME_LOW, 0), 0x1234_5678);

        // set_epoch_ns must also invalidate the previous latch
        rtc.set_epoch_ns(0x0000_0009_0000_0000);
        assert_eq!(rtc.read_u32(RTC_TIME_HIGH, 0), 9);
    }

    #[test]
    fn test_dtb_validator_rejects_misaligned_struct_and_overflow_prop() {
        let dtb = build_virt_dtb(DRAM_BASE, DEFAULT_DRAM_SIZE as u64, "");

        // 1. Misaligned off_dt_struct
        let mut misaligned = dtb.clone();
        let off = u32::from_be_bytes([misaligned[8], misaligned[9], misaligned[10], misaligned[11]]);
        misaligned[8..12].copy_from_slice(&(off + 2).to_be_bytes());
        assert!(validate_fdt(&misaligned).is_err());

        // 2. version < last_comp_version
        let mut bad_ver = dtb;
        bad_ver[20..24].copy_from_slice(&15u32.to_be_bytes());
        assert!(validate_fdt(&bad_ver).is_err());

        // 3. FDT_PROP with u32::MAX payload length must cleanly error without arithmetic panic
        let mut overflow_blob = vec![0u8; 88];
        overflow_blob[0..4].copy_from_slice(&FDT_MAGIC.to_be_bytes());
        overflow_blob[4..8].copy_from_slice(&88u32.to_be_bytes());
        overflow_blob[8..12].copy_from_slice(&56u32.to_be_bytes()); // off_dt_struct
        overflow_blob[12..16].copy_from_slice(&84u32.to_be_bytes()); // off_dt_strings
        overflow_blob[16..20].copy_from_slice(&40u32.to_be_bytes()); // off_mem_rsvmap
        overflow_blob[20..24].copy_from_slice(&FDT_VERSION.to_be_bytes());
        overflow_blob[24..28].copy_from_slice(&FDT_LAST_COMP_VERSION.to_be_bytes());
        overflow_blob[32..36].copy_from_slice(&4u32.to_be_bytes()); // size_dt_strings
        overflow_blob[36..40].copy_from_slice(&28u32.to_be_bytes()); // size_dt_struct
        overflow_blob[56..60].copy_from_slice(&FDT_BEGIN_NODE.to_be_bytes());
        overflow_blob[64..68].copy_from_slice(&FDT_PROP.to_be_bytes());
        overflow_blob[68..72].copy_from_slice(&u32::MAX.to_be_bytes());
        overflow_blob[76..80].copy_from_slice(&FDT_END_NODE.to_be_bytes());
        overflow_blob[80..84].copy_from_slice(&FDT_END.to_be_bytes());
        overflow_blob[84..88].copy_from_slice(b"x\0\0\0");
        assert!(validate_fdt(&overflow_blob).is_err());

        // 4. FDT_PROP outside of any node must fail validation
        let mut orphan_prop = vec![0u8; 76];
        orphan_prop[0..4].copy_from_slice(&FDT_MAGIC.to_be_bytes());
        orphan_prop[4..8].copy_from_slice(&76u32.to_be_bytes());
        orphan_prop[8..12].copy_from_slice(&56u32.to_be_bytes());
        orphan_prop[12..16].copy_from_slice(&72u32.to_be_bytes());
        orphan_prop[16..20].copy_from_slice(&40u32.to_be_bytes());
        orphan_prop[20..24].copy_from_slice(&FDT_VERSION.to_be_bytes());
        orphan_prop[24..28].copy_from_slice(&FDT_LAST_COMP_VERSION.to_be_bytes());
        orphan_prop[32..36].copy_from_slice(&4u32.to_be_bytes());
        orphan_prop[36..40].copy_from_slice(&16u32.to_be_bytes());
        orphan_prop[56..60].copy_from_slice(&FDT_PROP.to_be_bytes());
        orphan_prop[68..72].copy_from_slice(&FDT_END.to_be_bytes());
        orphan_prop[72..76].copy_from_slice(b"x\0\0\0");
        assert!(validate_fdt(&orphan_prop).is_err());
    }

    #[test]
    fn test_pmp_locked_tor_prev_addr_immutable_and_reserved_rw_denied() {
        let mut pmp = PmpUnit::new();
        pmp.write_pmpaddr(0, 0x8000_0000 >> 2);
        pmp.write_pmpaddr(1, 0x8000_1000 >> 2);

        // Lock entry 1 as TOR | R | W | L: both pmpaddr[0] and pmpaddr[1] must become immutable
        let cfg1 = (PMP_L | (1 << 3) | PMP_R | PMP_W) as u64;
        pmp.write_pmpcfg0(cfg1 << 8);

        pmp.write_pmpaddr(0, 0x1234);
        pmp.write_pmpaddr(1, 0x5678);
        assert_eq!(pmp.pmpaddr[0], 0x8000_0000 >> 2);
        assert_eq!(pmp.pmpaddr[1], 0x8000_1000 >> 2);

        // Writing pmpcfg0=0 must not unlock entry 1
        pmp.write_pmpcfg0(0);
        assert!(pmp.entry_locked(1));

        // Configure entry 2 with reserved R=0, W=1 covering [0x8000_2000, 0x8000_3000)
        pmp.write_pmpaddr(2, (0x8000_2000 >> 2) | 0x1FF);
        let cfg2 = (PMP_L | (3 << 3) | PMP_W) as u64;
        pmp.write_pmpcfg0((cfg1 << 8) | (cfg2 << 16));

        for priv_mode in [PRIV_MACHINE, 1u8] {
            for kind in [BusAccessKind::Load, BusAccessKind::Store, BusAccessKind::Fetch] {
                assert!(
                    !pmp.check(0x8000_2000, 4, priv_mode, kind),
                    "reserved R=0,W=1 entry must deny {kind:?} at priv {priv_mode}"
                );
            }
        }
    }
}
