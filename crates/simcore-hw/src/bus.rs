//! Full-system Physical Memory & MMIO Interconnect Bus (`bus.rs`).
//!
//! Routes physical addresses across the QEMU-`virt` compatible address space:
//! - `0x0010_1000 .. 0x0010_2000`: [`GoldfishRtc`] (`RTC`, IRQ `11`)
//! - `0x0200_0000 .. 0x0201_0000`: [`Clint`] (Core-Local Interrupter)
//! - `0x0C00_0000 .. 0x0C40_0000`: [`Plic`] (Platform-Level Interrupt Controller)
//! - `0x1000_0000 .. 0x1000_0100`: [`Uart16550`] (`UART0`, IRQ `10`)
//! - `0x1000_1000 .. 0x1000_2000`: [`VirtioBlk`] (`VIRTIO0`, IRQ `1`)
//! - `0x1000_2000 .. 0x1000_3000`: [`VirtioRng`] (`VIRTIO1`, IRQ `2`)
//! - `0x8000_0000 .. 0x8000_0000 + dram.size()`: [`Dram`] (cached via [`CacheProfiler`])

use crate::{
    BusAccessKind, BusError, CacheProfiler, Clint, Dram, GoldfishRtc, Plic, Uart16550, VirtioBlk,
    VirtioRng, CLINT_BASE, CLINT_SIZE, DEFAULT_DRAM_SIZE, DRAM_BASE, PLIC_BASE, PLIC_SIZE,
    RTC_BASE, RTC_IRQ, RTC_SIZE, UART0_BASE, UART0_IRQ, UART0_SIZE, VIRTIO0_BASE, VIRTIO0_IRQ,
    VIRTIO0_SIZE, VIRTIO1_BASE, VIRTIO1_IRQ, VIRTIO1_SIZE, VIRTIO_MMIO_CONFIG,
};

/// Snapshot of Hart 0 interrupt lines driven by CLINT and PLIC into `mip` / `sip`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IrqState {
    /// Machine Software Interrupt Pending (`CLINT.msip`).
    pub msip: bool,
    /// Machine Timer Interrupt Pending (`CLINT.mtime >= CLINT.mtimecmp`).
    pub mtip: bool,
    /// Machine External Interrupt Pending (`PLIC` Context 0).
    pub meip: bool,
    /// Supervisor External Interrupt Pending (`PLIC` Context 1).
    pub seip: bool,
}

/// Top-level system interconnect owning physical DRAM, MMIO peripherals, and the Cache/TLB profiler.
#[derive(Debug, Clone)]
pub struct SystemBus {
    /// Main physical memory starting at `0x8000_0000`.
    pub dram: Dram,
    /// NS16550A serial console at `0x1000_0000` (PLIC IRQ `10`).
    pub uart: Uart16550,
    /// Core-Local Interrupter at `0x0200_0000`.
    pub clint: Clint,
    /// Platform-Level Interrupt Controller at `0x0C00_0000`.
    pub plic: Plic,
    /// VirtIO-MMIO v2 block device at `0x1000_1000` (PLIC IRQ `1`).
    pub virtio_blk: VirtioBlk,
    /// VirtIO-MMIO v2 entropy / RNG device at `0x1000_2000` (PLIC IRQ `2`).
    pub virtio_rng: VirtioRng,
    /// Google Goldfish Real-Time Clock at `0x0010_1000` (PLIC IRQ `11`).
    pub rtc: GoldfishRtc,
    /// Teaching L1-I / L1-D / Unified L2 / Sv39 TLB hierarchy profiler.
    pub cache: CacheProfiler,
}

impl Default for SystemBus {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemBus {
    /// Creates a `SystemBus` with default 16 MiB DRAM, 64 KiB VirtIO disk, VirtIO RNG, Goldfish RTC, and Cache/TLB hierarchy.
    pub fn new() -> Self {
        Self::with_dram_size(DEFAULT_DRAM_SIZE)
    }

    /// Creates a `SystemBus` with a custom `dram_size` in bytes.
    pub fn with_dram_size(dram_size: usize) -> Self {
        Self {
            dram: Dram::new(dram_size),
            uart: Uart16550::new(),
            clint: Clint::new(),
            plic: Plic::new(),
            virtio_blk: VirtioBlk::new(),
            virtio_rng: VirtioRng::new(),
            rtc: GoldfishRtc::new(),
            cache: CacheProfiler::new(),
        }
    }

    /// Creates a `SystemBus` with custom `dram_size` and initial VirtIO block `disk_image`.
    pub fn with_dram_and_disk(dram_size: usize, disk_image: Vec<u8>) -> Self {
        Self {
            dram: Dram::new(dram_size),
            uart: Uart16550::new(),
            clint: Clint::new(),
            plic: Plic::new(),
            virtio_blk: VirtioBlk::with_disk_image(disk_image),
            virtio_rng: VirtioRng::new(),
            rtc: GoldfishRtc::new(),
            cache: CacheProfiler::new(),
        }
    }

    /// Resets DRAM, peripherals (preserving VirtIO disk image, RNG initial seed, & RTC base epoch), and cache/TLB statistics.
    pub fn reset(&mut self) {
        self.dram.clear();
        self.uart.reset();
        self.clint.reset();
        self.plic.reset();
        self.virtio_blk.reset_controller();
        self.virtio_rng.reset();
        self.rtc.reset();
        self.cache.reset();
    }

    /// Routes current device interrupt wires (`UART0`, `VIRTIO0`, `VIRTIO1`, `RTC`) into `PLIC` and returns [`IrqState`].
    #[inline]
    pub fn sync_irqs(&mut self) -> IrqState {
        self.rtc.poll_alarm(self.clint.mtime());
        self.plic.update_source(UART0_IRQ, self.uart.has_interrupt());
        self.plic
            .update_source(VIRTIO0_IRQ, self.virtio_blk.has_interrupt());
        self.plic
            .update_source(VIRTIO1_IRQ, self.virtio_rng.has_interrupt());
        self.plic.update_source(RTC_IRQ, self.rtc.has_interrupt());
        self.irq_state()
    }

    /// Returns the instantaneous [`IrqState`] for Hart 0 without advancing `CLINT` or mutating `PLIC` wires.
    #[inline]
    pub fn irq_state(&self) -> IrqState {
        self.irq_state_for_hart(0)
    }

    /// Returns the instantaneous [`IrqState`] for SMP core `hart` (`0..8`).
    #[inline]
    pub fn irq_state_for_hart(&self, hart: usize) -> IrqState {
        IrqState {
            msip: self.clint.sw_irq_pending_for(hart),
            mtip: self.clint.timer_irq_pending_for(hart),
            meip: self.plic.m_external_pending_for(hart),
            seip: self.plic.s_external_pending_for(hart),
        }
    }

    /// Advances `CLINT.mtime` by `cycles`, updates `RTC` and `PLIC` interrupt lines,
    /// and returns the resulting Hart 0 [`IrqState`].
    pub fn tick(&mut self, cycles: u64) -> IrqState {
        self.clint.tick(cycles);
        self.sync_irqs()
    }

    #[inline]
    fn in_region(paddr: u64, width: u64, base: u64, size: u64) -> Option<u64> {
        if paddr < base {
            return None;
        }
        let offset = paddr - base;
        let end = offset.checked_add(width)?;
        if end <= size {
            Some(offset)
        } else {
            None
        }
    }

    #[inline]
    fn check_mmio_not_fetch(paddr: u64, kind: BusAccessKind) -> Result<(), BusError> {
        if kind == BusAccessKind::Fetch {
            Err(BusError::DeviceFault(paddr))
        } else {
            Ok(())
        }
    }

    #[inline]
    fn handle_virtio_side_effects(&mut self) {
        if self.virtio_blk.take_notify_pending() {
            self.virtio_blk.process_queues(&mut self.dram);
        }
        self.plic
            .update_source(VIRTIO0_IRQ, self.virtio_blk.has_interrupt());
    }

    #[inline]
    fn handle_virtio_rng_side_effects(&mut self) {
        if self.virtio_rng.take_notify_pending() {
            self.virtio_rng.process_queues(&mut self.dram);
        }
        self.plic
            .update_source(VIRTIO1_IRQ, self.virtio_rng.has_interrupt());
    }

    #[inline]
    fn sync_rtc_irq(&mut self) {
        self.rtc.poll_alarm(self.clint.mtime());
        self.plic.update_source(RTC_IRQ, self.rtc.has_interrupt());
    }

    /// Reads an unsigned 8-bit integer at physical address `paddr`.
    pub fn read_u8(&mut self, paddr: u64, kind: BusAccessKind) -> Result<u8, BusError> {
        if let Some(off) = Self::in_region(paddr, 1, DRAM_BASE, self.dram.size() as u64) {
            let val = self.dram.read8(off as usize)?;
            self.cache.record_access(paddr, kind);
            return Ok(val);
        }
        if let Some(off) = Self::in_region(paddr, 1, UART0_BASE, UART0_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            let val = self.uart.read_reg(off);
            self.plic.update_source(UART0_IRQ, self.uart.has_interrupt());
            return Ok(val);
        }
        if let Some(off) = Self::in_region(paddr, 1, CLINT_BASE, CLINT_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            return Ok(self.clint.read_byte(off));
        }
        if let Some(off) = Self::in_region(paddr, 1, VIRTIO0_BASE, VIRTIO0_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            if off >= VIRTIO_MMIO_CONFIG {
                return Ok(self.virtio_blk.read_config_byte(off - VIRTIO_MMIO_CONFIG));
            }
            return Err(BusError::DeviceFault(paddr));
        }
        if let Some(off) = Self::in_region(paddr, 1, VIRTIO1_BASE, VIRTIO1_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            if (VIRTIO_MMIO_CONFIG..VIRTIO_MMIO_CONFIG + 0x10).contains(&off) {
                return Ok(self.virtio_rng.read_config_byte());
            }
            return Err(BusError::DeviceFault(paddr));
        }
        if Self::in_region(paddr, 1, PLIC_BASE, PLIC_SIZE).is_some()
            || Self::in_region(paddr, 1, RTC_BASE, RTC_SIZE).is_some()
        {
            return Err(BusError::DeviceFault(paddr));
        }
        Err(BusError::Unmapped(paddr))
    }

    /// Reads a little-endian unsigned 16-bit integer at physical address `paddr`.
    pub fn read_u16(&mut self, paddr: u64, kind: BusAccessKind) -> Result<u16, BusError> {
        if (paddr & 1) != 0 {
            return Err(BusError::Misaligned(paddr));
        }
        if let Some(off) = Self::in_region(paddr, 2, DRAM_BASE, self.dram.size() as u64) {
            let val = self.dram.read16(off as usize)?;
            self.cache.record_access(paddr, kind);
            return Ok(val);
        }
        if let Some(off) = Self::in_region(paddr, 2, UART0_BASE, UART0_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            let val = self.uart.read_reg(off) as u16;
            self.plic.update_source(UART0_IRQ, self.uart.has_interrupt());
            return Ok(val);
        }
        if let Some(off) = Self::in_region(paddr, 2, CLINT_BASE, CLINT_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            return Ok(self.clint.read_u16(off));
        }
        if let Some(off) = Self::in_region(paddr, 2, VIRTIO0_BASE, VIRTIO0_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            if off >= VIRTIO_MMIO_CONFIG {
                let b0 = self.virtio_blk.read_config_byte(off - VIRTIO_MMIO_CONFIG);
                let b1 = self
                    .virtio_blk
                    .read_config_byte(off + 1 - VIRTIO_MMIO_CONFIG);
                return Ok(u16::from_le_bytes([b0, b1]));
            }
            return Err(BusError::DeviceFault(paddr));
        }
        if let Some(off) = Self::in_region(paddr, 2, VIRTIO1_BASE, VIRTIO1_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            if (VIRTIO_MMIO_CONFIG..VIRTIO_MMIO_CONFIG + 0x10).contains(&off) {
                let mut out = [0u8; 2];
                self.virtio_rng.fill_entropy(&mut out);
                return Ok(u16::from_le_bytes(out));
            }
            return Err(BusError::DeviceFault(paddr));
        }
        if Self::in_region(paddr, 2, PLIC_BASE, PLIC_SIZE).is_some()
            || Self::in_region(paddr, 2, RTC_BASE, RTC_SIZE).is_some()
        {
            return Err(BusError::DeviceFault(paddr));
        }
        Err(BusError::Unmapped(paddr))
    }

    /// Reads a little-endian unsigned 32-bit integer at physical address `paddr`.
    ///
    /// Note: For `BusAccessKind::Fetch` inside DRAM, 2-byte alignment (`paddr & 1 == 0`) is permitted
    /// per the RISC-V Compressed (`RVC`, `IALIGN=16`) specification; all `Load` and MMIO accesses
    /// require natural 4-byte alignment (`paddr & 3 == 0`).
    pub fn read_u32(&mut self, paddr: u64, kind: BusAccessKind) -> Result<u32, BusError> {
        if let Some(off) = Self::in_region(paddr, 4, DRAM_BASE, self.dram.size() as u64) {
            if kind == BusAccessKind::Fetch {
                if (paddr & 1) != 0 {
                    return Err(BusError::Misaligned(paddr));
                }
            } else if (paddr & 3) != 0 {
                return Err(BusError::Misaligned(paddr));
            }
            let val = self.dram.read32(off as usize)?;
            self.cache.record_access(paddr, kind);
            return Ok(val);
        }

        if (paddr & 3) != 0 {
            return Err(BusError::Misaligned(paddr));
        }
        if let Some(off) = Self::in_region(paddr, 4, RTC_BASE, RTC_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            let val = self.rtc.read_u32(off, self.clint.mtime());
            self.plic.update_source(RTC_IRQ, self.rtc.has_interrupt());
            return Ok(val);
        }
        if let Some(off) = Self::in_region(paddr, 4, CLINT_BASE, CLINT_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            return Ok(self.clint.read_u32(off));
        }
        if let Some(off) = Self::in_region(paddr, 4, PLIC_BASE, PLIC_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            return Ok(self.plic.read_u32(off));
        }
        if let Some(off) = Self::in_region(paddr, 4, UART0_BASE, UART0_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            let val = self.uart.read_reg(off) as u32;
            self.plic.update_source(UART0_IRQ, self.uart.has_interrupt());
            return Ok(val);
        }
        if let Some(off) = Self::in_region(paddr, 4, VIRTIO0_BASE, VIRTIO0_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            return Ok(self.virtio_blk.read_u32(off));
        }
        if let Some(off) = Self::in_region(paddr, 4, VIRTIO1_BASE, VIRTIO1_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            return Ok(self.virtio_rng.read_u32(off));
        }
        Err(BusError::Unmapped(paddr))
    }

    /// Reads a little-endian unsigned 64-bit integer at physical address `paddr`.
    pub fn read_u64(&mut self, paddr: u64, kind: BusAccessKind) -> Result<u64, BusError> {
        if (paddr & 7) != 0 {
            return Err(BusError::Misaligned(paddr));
        }
        if let Some(off) = Self::in_region(paddr, 8, DRAM_BASE, self.dram.size() as u64) {
            let val = self.dram.read64(off as usize)?;
            self.cache.record_access(paddr, kind);
            return Ok(val);
        }
        if let Some(off) = Self::in_region(paddr, 8, RTC_BASE, RTC_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            let mtime = self.clint.mtime();
            let lo = self.rtc.read_u32(off, mtime) as u64;
            let hi = self.rtc.read_u32(off + 4, mtime) as u64;
            self.plic.update_source(RTC_IRQ, self.rtc.has_interrupt());
            return Ok(lo | (hi << 32));
        }
        if let Some(off) = Self::in_region(paddr, 8, CLINT_BASE, CLINT_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            return Ok(self.clint.read_u64(off));
        }
        if let Some(off) = Self::in_region(paddr, 8, PLIC_BASE, PLIC_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            let lo = self.plic.read_u32(off) as u64;
            let hi = self.plic.read_u32(off + 4) as u64;
            return Ok(lo | (hi << 32));
        }
        if let Some(off) = Self::in_region(paddr, 8, UART0_BASE, UART0_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            let val = self.uart.read_reg(off) as u64;
            self.plic.update_source(UART0_IRQ, self.uart.has_interrupt());
            return Ok(val);
        }
        if let Some(off) = Self::in_region(paddr, 8, VIRTIO0_BASE, VIRTIO0_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            let lo = self.virtio_blk.read_u32(off) as u64;
            let hi = self.virtio_blk.read_u32(off + 4) as u64;
            return Ok(lo | (hi << 32));
        }
        if let Some(off) = Self::in_region(paddr, 8, VIRTIO1_BASE, VIRTIO1_SIZE) {
            Self::check_mmio_not_fetch(paddr, kind)?;
            let lo = self.virtio_rng.read_u32(off) as u64;
            let hi = self.virtio_rng.read_u32(off + 4) as u64;
            return Ok(lo | (hi << 32));
        }
        Err(BusError::Unmapped(paddr))
    }

    /// Writes an unsigned 8-bit integer `val` at physical address `paddr`.
    pub fn write_u8(&mut self, paddr: u64, val: u8) -> Result<(), BusError> {
        if let Some(off) = Self::in_region(paddr, 1, DRAM_BASE, self.dram.size() as u64) {
            self.dram.write8(off as usize, val)?;
            self.cache.record_access(paddr, BusAccessKind::Store);
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 1, UART0_BASE, UART0_SIZE) {
            self.uart.write_reg(off, val);
            self.plic.update_source(UART0_IRQ, self.uart.has_interrupt());
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 1, CLINT_BASE, CLINT_SIZE) {
            self.clint.write_byte(off, val);
            self.sync_rtc_irq();
            return Ok(());
        }
        if Self::in_region(paddr, 1, PLIC_BASE, PLIC_SIZE).is_some()
            || Self::in_region(paddr, 1, VIRTIO0_BASE, VIRTIO0_SIZE).is_some()
            || Self::in_region(paddr, 1, VIRTIO1_BASE, VIRTIO1_SIZE).is_some()
            || Self::in_region(paddr, 1, RTC_BASE, RTC_SIZE).is_some()
        {
            return Err(BusError::DeviceFault(paddr));
        }
        Err(BusError::Unmapped(paddr))
    }

    /// Writes a little-endian unsigned 16-bit integer `val` at physical address `paddr`.
    pub fn write_u16(&mut self, paddr: u64, val: u16) -> Result<(), BusError> {
        if (paddr & 1) != 0 {
            return Err(BusError::Misaligned(paddr));
        }
        if let Some(off) = Self::in_region(paddr, 2, DRAM_BASE, self.dram.size() as u64) {
            self.dram.write16(off as usize, val)?;
            self.cache.record_access(paddr, BusAccessKind::Store);
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 2, UART0_BASE, UART0_SIZE) {
            self.uart.write_reg(off, (val & 0xff) as u8);
            self.plic.update_source(UART0_IRQ, self.uart.has_interrupt());
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 2, CLINT_BASE, CLINT_SIZE) {
            self.clint.write_u16(off, val);
            self.sync_rtc_irq();
            return Ok(());
        }
        if Self::in_region(paddr, 2, PLIC_BASE, PLIC_SIZE).is_some()
            || Self::in_region(paddr, 2, VIRTIO0_BASE, VIRTIO0_SIZE).is_some()
            || Self::in_region(paddr, 2, VIRTIO1_BASE, VIRTIO1_SIZE).is_some()
            || Self::in_region(paddr, 2, RTC_BASE, RTC_SIZE).is_some()
        {
            return Err(BusError::DeviceFault(paddr));
        }
        Err(BusError::Unmapped(paddr))
    }

    /// Writes a little-endian unsigned 32-bit integer `val` at physical address `paddr`.
    pub fn write_u32(&mut self, paddr: u64, val: u32) -> Result<(), BusError> {
        if (paddr & 3) != 0 {
            return Err(BusError::Misaligned(paddr));
        }
        if let Some(off) = Self::in_region(paddr, 4, DRAM_BASE, self.dram.size() as u64) {
            self.dram.write32(off as usize, val)?;
            self.cache.record_access(paddr, BusAccessKind::Store);
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 4, RTC_BASE, RTC_SIZE) {
            self.rtc.write_u32(off, val, self.clint.mtime());
            self.plic.update_source(RTC_IRQ, self.rtc.has_interrupt());
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 4, CLINT_BASE, CLINT_SIZE) {
            self.clint.write_u32(off, val);
            self.sync_rtc_irq();
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 4, PLIC_BASE, PLIC_SIZE) {
            self.plic.write_u32(off, val);
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 4, UART0_BASE, UART0_SIZE) {
            self.uart.write_reg(off, (val & 0xff) as u8);
            self.plic.update_source(UART0_IRQ, self.uart.has_interrupt());
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 4, VIRTIO0_BASE, VIRTIO0_SIZE) {
            self.virtio_blk.write_u32(off, val);
            self.handle_virtio_side_effects();
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 4, VIRTIO1_BASE, VIRTIO1_SIZE) {
            self.virtio_rng.write_u32(off, val);
            self.handle_virtio_rng_side_effects();
            return Ok(());
        }
        Err(BusError::Unmapped(paddr))
    }

    /// Writes a little-endian unsigned 64-bit integer `val` at physical address `paddr`.
    pub fn write_u64(&mut self, paddr: u64, val: u64) -> Result<(), BusError> {
        if (paddr & 7) != 0 {
            return Err(BusError::Misaligned(paddr));
        }
        if let Some(off) = Self::in_region(paddr, 8, DRAM_BASE, self.dram.size() as u64) {
            self.dram.write64(off as usize, val)?;
            self.cache.record_access(paddr, BusAccessKind::Store);
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 8, RTC_BASE, RTC_SIZE) {
            let mtime = self.clint.mtime();
            if off == 0x00 || off == 0x08 {
                self.rtc.write_u32(off + 4, (val >> 32) as u32, mtime);
                self.rtc.write_u32(off, val as u32, mtime);
            } else {
                self.rtc.write_u32(off, val as u32, mtime);
                self.rtc.write_u32(off + 4, (val >> 32) as u32, mtime);
            }
            self.plic.update_source(RTC_IRQ, self.rtc.has_interrupt());
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 8, CLINT_BASE, CLINT_SIZE) {
            self.clint.write_u64(off, val);
            self.sync_rtc_irq();
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 8, PLIC_BASE, PLIC_SIZE) {
            self.plic.write_u32(off, val as u32);
            self.plic.write_u32(off + 4, (val >> 32) as u32);
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 8, UART0_BASE, UART0_SIZE) {
            self.uart.write_reg(off, (val & 0xff) as u8);
            self.plic.update_source(UART0_IRQ, self.uart.has_interrupt());
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 8, VIRTIO0_BASE, VIRTIO0_SIZE) {
            self.virtio_blk.write_u32(off, val as u32);
            self.virtio_blk.write_u32(off + 4, (val >> 32) as u32);
            self.handle_virtio_side_effects();
            return Ok(());
        }
        if let Some(off) = Self::in_region(paddr, 8, VIRTIO1_BASE, VIRTIO1_SIZE) {
            self.virtio_rng.write_u32(off, val as u32);
            self.virtio_rng.write_u32(off + 4, (val >> 32) as u32);
            self.handle_virtio_rng_side_effects();
            return Ok(());
        }
        Err(BusError::Unmapped(paddr))
    }

    #[inline]
    fn peek_one_byte(&self, paddr: u64) -> u8 {
        if let Some(off) = Self::in_region(paddr, 1, DRAM_BASE, self.dram.size() as u64) {
            return self.dram.read8(off as usize).unwrap_or(0);
        }
        if let Some(off) = Self::in_region(paddr, 1, RTC_BASE, RTC_SIZE) {
            let word = self.rtc.peek_u32(off & !3, self.clint.mtime());
            return word.to_le_bytes()[(off & 3) as usize];
        }
        if let Some(off) = Self::in_region(paddr, 1, UART0_BASE, UART0_SIZE) {
            return self.uart.peek_reg(off);
        }
        if let Some(off) = Self::in_region(paddr, 1, CLINT_BASE, CLINT_SIZE) {
            return self.clint.read_byte(off);
        }
        if let Some(off) = Self::in_region(paddr, 1, PLIC_BASE, PLIC_SIZE) {
            let word = self.plic.peek_u32(off & !3);
            return word.to_le_bytes()[(off & 3) as usize];
        }
        if let Some(off) = Self::in_region(paddr, 1, VIRTIO0_BASE, VIRTIO0_SIZE) {
            if (VIRTIO_MMIO_CONFIG..VIRTIO_MMIO_CONFIG + 8).contains(&off) {
                return self.virtio_blk.read_config_byte(off - VIRTIO_MMIO_CONFIG);
            }
            let word = self.virtio_blk.peek_u32(off & !3);
            return word.to_le_bytes()[(off & 3) as usize];
        }
        if let Some(off) = Self::in_region(paddr, 1, VIRTIO1_BASE, VIRTIO1_SIZE) {
            let word = self.virtio_rng.peek_u32(off & !3);
            return word.to_le_bytes()[(off & 3) as usize];
        }
        0
    }

    /// Reads `len` bytes starting at `paddr` WITHOUT side effects (never pops UART RX,
    /// never latches RTC `TIME_HIGH`, never advances `VirtioRng` PRNG, never claims PLIC IRQs,
    /// never mutates Cache/TLB counters). Unmapped bytes return `0`.
    pub fn peek_bytes(&self, paddr: u64, len: usize) -> Vec<u8> {
        if let Some(off) = Self::in_region(paddr, len as u64, DRAM_BASE, self.dram.size() as u64) {
            if let Some(slice) = self.dram.slice(off as usize, len) {
                return slice.to_vec();
            }
        }
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            out.push(self.peek_one_byte(paddr.wrapping_add(i as u64)));
        }
        out
    }
}
