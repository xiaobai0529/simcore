//! VirtIO-MMIO v2 Block Device (`virtio_blk.rs`).
//!
//! Mapped at [`VIRTIO0_BASE`](crate::VIRTIO0_BASE) (`0x1000_1000`, size `0x1000`) with IRQ
//! [`VIRTIO0_IRQ`](crate::VIRTIO0_IRQ) (`1`). Implements the OASIS VirtIO 1.0/1.2 non-legacy
//! MMIO v2 register interface (`MagicValue = 0x74726976`, `Version = 2`, `DeviceID = 2`,
//! `VendorID = 0x554d4551`) and full Split Virtqueue descriptor-chain processing directly
//! against [`Dram`].
//!
//! In addition to standard Split Virtqueue DMA, an optional teaching Direct-DMA register window
//! is exposed at `+0x200..+0x218` for rapid hardware bring-up diagnostics, while `+0x000..+0x1ff`
//! strictly adheres to the standard VirtIO-MMIO v2 layout.

use crate::{Dram, DRAM_BASE};

/// VirtIO-MMIO magic value `"virt"` in little-endian (`0x74726976`).
pub const VIRTIO_MAGIC: u32 = 0x7472_6976;
/// VirtIO-MMIO modern version (`2`).
pub const VIRTIO_VERSION: u32 = 2;
/// VirtIO device ID for a block device (`2`).
pub const VIRTIO_DEV_BLK: u32 = 2;
/// VirtIO vendor ID `"QEMU"` (`0x554d4551`).
pub const VIRTIO_VENDOR_ID: u32 = 0x554d_4551;
/// Maximum number of descriptors supported per Virtqueue (`128`).
pub const VIRTIO_QUEUE_NUM_MAX: u32 = 128;
/// Standard block sector size in bytes (`512`).
pub const SECTOR_SIZE: usize = 512;
/// Default zero-initialized disk size (`64 KiB` = `128` sectors).
pub const DEFAULT_DISK_SIZE: usize = 64 * 1024;

// VirtIO-MMIO v2 register offsets
/// MagicValue register offset (`R`).
pub const VIRTIO_MMIO_MAGIC_VALUE: u64 = 0x000;
/// Version register offset (`R`).
pub const VIRTIO_MMIO_VERSION: u64 = 0x004;
/// DeviceID register offset (`R`).
pub const VIRTIO_MMIO_DEVICE_ID: u64 = 0x008;
/// VendorID register offset (`R`).
pub const VIRTIO_MMIO_VENDOR_ID: u64 = 0x00c;
/// DeviceFeatures word register offset (`R`).
pub const VIRTIO_MMIO_DEVICE_FEATURES: u64 = 0x010;
/// DeviceFeaturesSel selector offset (`W`).
pub const VIRTIO_MMIO_DEVICE_FEATURES_SEL: u64 = 0x014;
/// DriverFeatures word register offset (`W`).
pub const VIRTIO_MMIO_DRIVER_FEATURES: u64 = 0x020;
/// DriverFeaturesSel selector offset (`W`).
pub const VIRTIO_MMIO_DRIVER_FEATURES_SEL: u64 = 0x024;
/// Legacy GuestPageSize register offset (`W`, compatibility fallback).
pub const VIRTIO_MMIO_GUEST_PAGE_SIZE: u64 = 0x028;
/// QueueSel register offset (`W`).
pub const VIRTIO_MMIO_QUEUE_SEL: u64 = 0x030;
/// QueueNumMax register offset (`R`).
pub const VIRTIO_MMIO_QUEUE_NUM_MAX: u64 = 0x034;
/// QueueNum register offset (`W`).
pub const VIRTIO_MMIO_QUEUE_NUM: u64 = 0x038;
/// Legacy QueueAlign register offset (`W`, compatibility fallback).
pub const VIRTIO_MMIO_QUEUE_ALIGN: u64 = 0x03c;
/// Legacy QueuePFN register offset (`RW`, compatibility fallback).
pub const VIRTIO_MMIO_QUEUE_PFN: u64 = 0x040;
/// QueueReady register offset (`RW`).
pub const VIRTIO_MMIO_QUEUE_READY: u64 = 0x044;
/// QueueNotify register offset (`W`).
pub const VIRTIO_MMIO_QUEUE_NOTIFY: u64 = 0x050;
/// InterruptStatus register offset (`R`).
pub const VIRTIO_MMIO_INTERRUPT_STATUS: u64 = 0x060;
/// InterruptAck register offset (`W`).
pub const VIRTIO_MMIO_INTERRUPT_ACK: u64 = 0x064;
/// Device Status register offset (`RW`).
pub const VIRTIO_MMIO_STATUS: u64 = 0x070;
/// QueueDescLow physical address bits `[31:0]` (`RW`).
pub const VIRTIO_MMIO_QUEUE_DESC_LOW: u64 = 0x080;
/// QueueDescHigh physical address bits `[63:32]` (`RW`).
pub const VIRTIO_MMIO_QUEUE_DESC_HIGH: u64 = 0x084;
/// QueueDriverLow (Available Ring) physical address bits `[31:0]` (`RW`).
pub const VIRTIO_MMIO_QUEUE_DRIVER_LOW: u64 = 0x090;
/// QueueDriverHigh (Available Ring) physical address bits `[63:32]` (`RW`).
pub const VIRTIO_MMIO_QUEUE_DRIVER_HIGH: u64 = 0x094;
/// QueueDeviceLow (Used Ring) physical address bits `[31:0]` (`RW`).
pub const VIRTIO_MMIO_QUEUE_DEVICE_LOW: u64 = 0x0a0;
/// QueueDeviceHigh (Used Ring) physical address bits `[63:32]` (`RW`).
pub const VIRTIO_MMIO_QUEUE_DEVICE_HIGH: u64 = 0x0a4;
/// ConfigGeneration register offset (`R`).
pub const VIRTIO_MMIO_CONFIG_GENERATION: u64 = 0x0fc;
/// Device-specific configuration space base (`+0x100`, 64-bit `capacity` in 512-byte sectors).
pub const VIRTIO_MMIO_CONFIG: u64 = 0x100;

// Optional Teaching Direct-DMA registers (+0x200..+0x218)
/// Direct-DMA target sector low 32 bits (`RW`).
pub const VIRTIO_DMA_SECTOR_LOW: u64 = 0x200;
/// Direct-DMA target sector high 32 bits (`RW`).
pub const VIRTIO_DMA_SECTOR_HIGH: u64 = 0x204;
/// Direct-DMA guest physical buffer address low 32 bits (`RW`).
pub const VIRTIO_DMA_PADDR_LOW: u64 = 0x208;
/// Direct-DMA guest physical buffer address high 32 bits (`RW`).
pub const VIRTIO_DMA_PADDR_HIGH: u64 = 0x20c;
/// Direct-DMA command trigger (`W`: `1` = Read 1 sector to DRAM, `2` = Write 1 sector from DRAM).
pub const VIRTIO_DMA_CMD: u64 = 0x210;
/// Direct-DMA completion status (`R`: `0` = OK, `1` = I/O error).
pub const VIRTIO_DMA_STATUS: u64 = 0x214;

// VirtIO device status bits
/// Guest OS has found the device and recognized it as a valid VirtIO device.
pub const VIRTIO_STATUS_ACKNOWLEDGE: u32 = 1;
/// Guest OS knows how to drive the device.
pub const VIRTIO_STATUS_DRIVER: u32 = 2;
/// Driver is set up and ready to drive the device.
pub const VIRTIO_STATUS_DRIVER_OK: u32 = 4;
/// Driver has acknowledged all the features it understands.
pub const VIRTIO_STATUS_FEATURES_OK: u32 = 8;

// VirtIO interrupt status bits
/// Used Buffer Notification bit in `InterruptStatus`.
pub const VIRTIO_INT_USED_RING: u32 = 1;

// Split Virtqueue descriptor flags
/// Buffer continues via the `next` field.
pub const VIRTQ_DESC_F_NEXT: u16 = 1;
/// Buffer is write-only for the device (read-only for driver).
pub const VIRTQ_DESC_F_WRITE: u16 = 2;

// VirtIO Block request types & status codes
/// Read sector(s) from disk into guest memory.
pub const VIRTIO_BLK_T_IN: u32 = 0;
/// Write sector(s) from guest memory onto disk.
pub const VIRTIO_BLK_T_OUT: u32 = 1;
/// Cache flush command.
pub const VIRTIO_BLK_T_FLUSH: u32 = 4;

/// Request succeeded.
pub const VIRTIO_BLK_S_OK: u8 = 0;
/// Device or driver I/O error (e.g., out-of-range sector or buffer).
pub const VIRTIO_BLK_S_IOERR: u8 = 1;
/// Unsupported request type.
pub const VIRTIO_BLK_S_UNSUPP: u8 = 2;

/// Parsed 16-byte Split Virtqueue descriptor (`struct virtq_desc`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtqDesc {
    /// Guest physical address of the buffer.
    pub addr: u64,
    /// Length of the buffer in bytes.
    pub len: u32,
    /// Descriptor flags (`VIRTQ_DESC_F_NEXT`, `VIRTQ_DESC_F_WRITE`).
    pub flags: u16,
    /// Index of chained next descriptor when `VIRTQ_DESC_F_NEXT` is set.
    pub next: u16,
}

impl VirtqDesc {
    /// Encodes this 16-byte descriptor in little-endian byte order.
    pub fn to_le_bytes(self) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[0..8].copy_from_slice(&self.addr.to_le_bytes());
        out[8..12].copy_from_slice(&self.len.to_le_bytes());
        out[12..14].copy_from_slice(&self.flags.to_le_bytes());
        out[14..16].copy_from_slice(&self.next.to_le_bytes());
        out
    }
}

/// Standard 16-byte VirtIO block request header (`struct virtio_blk_req_hdr`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtioBlkReqHeader {
    /// Request type (`VIRTIO_BLK_T_IN = 0`, `VIRTIO_BLK_T_OUT = 1`, `VIRTIO_BLK_T_FLUSH = 4`).
    pub req_type: u32,
    /// Reserved field (must be `0`).
    pub reserved: u32,
    /// Starting 512-byte sector number.
    pub sector: u64,
}

impl VirtioBlkReqHeader {
    /// Encodes this 16-byte block request header in little-endian byte order.
    pub fn to_le_bytes(self) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[0..4].copy_from_slice(&self.req_type.to_le_bytes());
        out[4..8].copy_from_slice(&self.reserved.to_le_bytes());
        out[8..16].copy_from_slice(&self.sector.to_le_bytes());
        out
    }
}

/// VirtIO-MMIO v2 Block Device controller.
#[derive(Debug, Clone)]
pub struct VirtioBlk {
    disk: Vec<u8>,
    device_features_sel: u32,
    driver_features: u64,
    driver_features_sel: u32,
    guest_page_size: u32,
    queue_sel: u32,
    queue_num: u32,
    queue_align: u32,
    queue_pfn: u32,
    queue_ready: u32,
    interrupt_status: u32,
    status: u32,
    desc_addr: u64,
    avail_addr: u64,
    used_addr: u64,
    last_avail_idx: u16,
    notify_pending: bool,
    dma_sector: u64,
    dma_paddr: u64,
    dma_cmd: u32,
    dma_status: u32,
    processed_count: u64,
}

impl Default for VirtioBlk {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtioBlk {
    /// Creates a VirtIO-MMIO block device backed by a default 64 KiB (128-sector) zeroed disk.
    pub fn new() -> Self {
        Self::with_disk_image(vec![0u8; DEFAULT_DISK_SIZE])
    }

    /// Creates a VirtIO-MMIO block device initialized with `data` as its raw sector image.
    pub fn with_disk_image(data: Vec<u8>) -> Self {
        Self {
            disk: data,
            device_features_sel: 0,
            driver_features: 0,
            driver_features_sel: 0,
            guest_page_size: 4096,
            queue_sel: 0,
            queue_num: 0,
            queue_align: 4096,
            queue_pfn: 0,
            queue_ready: 0,
            interrupt_status: 0,
            status: 0,
            desc_addr: 0,
            avail_addr: 0,
            used_addr: 0,
            last_avail_idx: 0,
            notify_pending: false,
            dma_sector: 0,
            dma_paddr: 0,
            dma_cmd: 0,
            dma_status: 0,
            processed_count: 0,
        }
    }

    /// Replaces the backing disk image and resets controller state.
    pub fn set_disk_image(&mut self, data: Vec<u8>) {
        *self = Self::with_disk_image(data);
    }

    /// Resets controller MMIO registers and Virtqueue state while preserving the disk image.
    pub fn reset_controller(&mut self) {
        self.device_features_sel = 0;
        self.driver_features = 0;
        self.driver_features_sel = 0;
        self.guest_page_size = 4096;
        self.queue_sel = 0;
        self.queue_num = 0;
        self.queue_align = 4096;
        self.queue_pfn = 0;
        self.queue_ready = 0;
        self.interrupt_status = 0;
        self.status = 0;
        self.desc_addr = 0;
        self.avail_addr = 0;
        self.used_addr = 0;
        self.last_avail_idx = 0;
        self.notify_pending = false;
        self.dma_cmd = 0;
        self.dma_status = 0;
    }

    /// Returns an immutable slice of the raw backing disk image.
    #[inline]
    pub fn disk_slice(&self) -> &[u8] {
        &self.disk
    }

    /// Returns a mutable slice of the raw backing disk image.
    #[inline]
    pub fn disk_mut(&mut self) -> &mut [u8] {
        &mut self.disk
    }

    /// Returns the total disk capacity in 512-byte sectors.
    #[inline]
    pub fn capacity_sectors(&self) -> u64 {
        (self.disk.len() / SECTOR_SIZE) as u64
    }

    /// Returns the number of Virtqueue / DMA block requests completed so far.
    #[inline]
    pub fn requests_processed(&self) -> u64 {
        self.processed_count
    }

    /// Returns `true` when the VirtIO interrupt line (`VIRTIO0_IRQ = 1`) is asserted.
    #[inline]
    pub fn has_interrupt(&self) -> bool {
        (self.interrupt_status & 0x03) != 0
    }

    /// Consumes and returns whether a `QueueNotify` or Direct-DMA command needs DRAM execution.
    #[inline]
    pub fn take_notify_pending(&mut self) -> bool {
        let pending = self.notify_pending || self.dma_cmd != 0;
        self.notify_pending = false;
        pending
    }

    /// Reads a single byte from the device-specific Config region (`+0x100..+0x108`).
    pub fn read_config_byte(&self, config_offset: u64) -> u8 {
        if config_offset < 8 {
            let cap = self.capacity_sectors().to_le_bytes();
            cap[config_offset as usize]
        } else {
            0
        }
    }

    /// Reads a 32-bit aligned VirtIO-MMIO register at `offset` (side-effect free).
    pub fn peek_u32(&self, offset: u64) -> u32 {
        match offset {
            VIRTIO_MMIO_MAGIC_VALUE => VIRTIO_MAGIC,
            VIRTIO_MMIO_VERSION => VIRTIO_VERSION,
            VIRTIO_MMIO_DEVICE_ID => VIRTIO_DEV_BLK,
            VIRTIO_MMIO_VENDOR_ID => VIRTIO_VENDOR_ID,
            VIRTIO_MMIO_DEVICE_FEATURES => {
                if self.device_features_sel == 1 {
                    1 // VIRTIO_F_VERSION_1 (bit 32)
                } else {
                    0
                }
            }
            VIRTIO_MMIO_QUEUE_NUM_MAX => {
                if self.queue_sel == 0 {
                    VIRTIO_QUEUE_NUM_MAX
                } else {
                    0
                }
            }
            VIRTIO_MMIO_QUEUE_PFN => {
                if self.queue_sel == 0 {
                    self.queue_pfn
                } else {
                    0
                }
            }
            VIRTIO_MMIO_QUEUE_READY => {
                if self.queue_sel == 0 {
                    self.queue_ready
                } else {
                    0
                }
            }
            VIRTIO_MMIO_INTERRUPT_STATUS => self.interrupt_status,
            VIRTIO_MMIO_STATUS => self.status,
            VIRTIO_MMIO_QUEUE_DESC_LOW => self.desc_addr as u32,
            VIRTIO_MMIO_QUEUE_DESC_HIGH => (self.desc_addr >> 32) as u32,
            VIRTIO_MMIO_QUEUE_DRIVER_LOW => self.avail_addr as u32,
            VIRTIO_MMIO_QUEUE_DRIVER_HIGH => (self.avail_addr >> 32) as u32,
            VIRTIO_MMIO_QUEUE_DEVICE_LOW => self.used_addr as u32,
            VIRTIO_MMIO_QUEUE_DEVICE_HIGH => (self.used_addr >> 32) as u32,
            VIRTIO_MMIO_CONFIG_GENERATION => 0,
            0x100 => self.capacity_sectors() as u32,
            0x104 => (self.capacity_sectors() >> 32) as u32,
            VIRTIO_DMA_SECTOR_LOW => self.dma_sector as u32,
            VIRTIO_DMA_SECTOR_HIGH => (self.dma_sector >> 32) as u32,
            VIRTIO_DMA_PADDR_LOW => self.dma_paddr as u32,
            VIRTIO_DMA_PADDR_HIGH => (self.dma_paddr >> 32) as u32,
            VIRTIO_DMA_STATUS => self.dma_status,
            _ => 0,
        }
    }

    /// Reads a 32-bit aligned VirtIO-MMIO register at `offset`.
    #[inline]
    pub fn read_u32(&mut self, offset: u64) -> u32 {
        self.peek_u32(offset)
    }

    /// Writes a 32-bit aligned VirtIO-MMIO register at `offset`.
    pub fn write_u32(&mut self, offset: u64, val: u32) {
        match offset {
            VIRTIO_MMIO_DEVICE_FEATURES_SEL => self.device_features_sel = val,
            VIRTIO_MMIO_DRIVER_FEATURES => {
                if self.driver_features_sel == 0 {
                    self.driver_features =
                        (self.driver_features & 0xFFFF_FFFF_0000_0000) | (val as u64);
                } else if self.driver_features_sel == 1 {
                    self.driver_features =
                        (self.driver_features & 0x0000_0000_FFFF_FFFF) | ((val as u64) << 32);
                }
            }
            VIRTIO_MMIO_DRIVER_FEATURES_SEL => self.driver_features_sel = val,
            VIRTIO_MMIO_GUEST_PAGE_SIZE => {
                if val != 0 {
                    self.guest_page_size = val;
                }
            }
            VIRTIO_MMIO_QUEUE_SEL => self.queue_sel = val,
            VIRTIO_MMIO_QUEUE_NUM => {
                if self.queue_sel == 0 {
                    self.queue_num = val.min(VIRTIO_QUEUE_NUM_MAX);
                }
            }
            VIRTIO_MMIO_QUEUE_ALIGN => {
                if self.queue_sel == 0 && val != 0 {
                    self.queue_align = val;
                }
            }
            VIRTIO_MMIO_QUEUE_PFN => {
                if self.queue_sel == 0 {
                    self.queue_pfn = val;
                }
            }
            VIRTIO_MMIO_QUEUE_READY => {
                if self.queue_sel == 0 {
                    self.queue_ready = val & 1;
                }
            }
            VIRTIO_MMIO_QUEUE_NOTIFY => {
                if val == 0 {
                    self.notify_pending = true;
                }
            }
            VIRTIO_MMIO_INTERRUPT_ACK => {
                self.interrupt_status &= !val;
            }
            VIRTIO_MMIO_STATUS => {
                if val == 0 {
                    self.reset_controller();
                } else {
                    self.status = val;
                }
            }
            VIRTIO_MMIO_QUEUE_DESC_LOW => {
                if self.queue_sel == 0 {
                    self.desc_addr = (self.desc_addr & 0xFFFF_FFFF_0000_0000) | (val as u64);
                }
            }
            VIRTIO_MMIO_QUEUE_DESC_HIGH => {
                if self.queue_sel == 0 {
                    self.desc_addr = (self.desc_addr & 0x0000_0000_FFFF_FFFF) | ((val as u64) << 32);
                }
            }
            VIRTIO_MMIO_QUEUE_DRIVER_LOW => {
                if self.queue_sel == 0 {
                    self.avail_addr = (self.avail_addr & 0xFFFF_FFFF_0000_0000) | (val as u64);
                }
            }
            VIRTIO_MMIO_QUEUE_DRIVER_HIGH => {
                if self.queue_sel == 0 {
                    self.avail_addr =
                        (self.avail_addr & 0x0000_0000_FFFF_FFFF) | ((val as u64) << 32);
                }
            }
            VIRTIO_MMIO_QUEUE_DEVICE_LOW => {
                if self.queue_sel == 0 {
                    self.used_addr = (self.used_addr & 0xFFFF_FFFF_0000_0000) | (val as u64);
                }
            }
            VIRTIO_MMIO_QUEUE_DEVICE_HIGH => {
                if self.queue_sel == 0 {
                    self.used_addr = (self.used_addr & 0x0000_0000_FFFF_FFFF) | ((val as u64) << 32);
                }
            }
            VIRTIO_DMA_SECTOR_LOW => {
                self.dma_sector = (self.dma_sector & 0xFFFF_FFFF_0000_0000) | (val as u64);
            }
            VIRTIO_DMA_SECTOR_HIGH => {
                self.dma_sector = (self.dma_sector & 0x0000_0000_FFFF_FFFF) | ((val as u64) << 32);
            }
            VIRTIO_DMA_PADDR_LOW => {
                self.dma_paddr = (self.dma_paddr & 0xFFFF_FFFF_0000_0000) | (val as u64);
            }
            VIRTIO_DMA_PADDR_HIGH => {
                self.dma_paddr = (self.dma_paddr & 0x0000_0000_FFFF_FFFF) | ((val as u64) << 32);
            }
            VIRTIO_DMA_CMD => {
                self.dma_cmd = val;
            }
            _ => {}
        }
    }

    #[inline]
    fn paddr_to_dram_offset(paddr: u64) -> Option<usize> {
        paddr.checked_sub(DRAM_BASE).map(|off| off as usize)
    }

    fn read_desc(dram: &Dram, desc_table_addr: u64, idx: u16) -> Option<VirtqDesc> {
        let addr = desc_table_addr.checked_add((idx as u64) * 16)?;
        let off = Self::paddr_to_dram_offset(addr)?;
        let addr_val = dram.read64(off).ok()?;
        let len_val = dram.read32(off + 8).ok()?;
        let flags_val = dram.read16(off + 12).ok()?;
        let next_val = dram.read16(off + 14).ok()?;
        Some(VirtqDesc {
            addr: addr_val,
            len: len_val,
            flags: flags_val,
            next: next_val,
        })
    }

    fn resolve_queue_addrs(&self) -> Option<(u64, u64, u64)> {
        if self.desc_addr != 0 && self.avail_addr != 0 && self.used_addr != 0 {
            Some((self.desc_addr, self.avail_addr, self.used_addr))
        } else if self.queue_pfn != 0 {
            // Legacy v1 layout compatibility fallback
            let base = (self.queue_pfn as u64).checked_mul(self.guest_page_size as u64)?;
            let qnum = self.queue_num as u64;
            let desc = base;
            let avail = desc.checked_add(16 * qnum)?;
            let align = (self.queue_align as u64).max(4);
            let used_unaligned = avail.checked_add(6 + 2 * qnum)?;
            let used = (used_unaligned.checked_add(align - 1)? / align).checked_mul(align)?;
            Some((desc, avail, used))
        } else {
            None
        }
    }

    fn process_direct_dma(&mut self, dram: &mut Dram) {
        let cmd = self.dma_cmd;
        if cmd == 0 {
            return;
        }
        self.dma_cmd = 0;
        let Some(disk_off) = (self.dma_sector as usize).checked_mul(SECTOR_SIZE) else {
            self.dma_status = VIRTIO_BLK_S_IOERR as u32;
            return;
        };
        let Some(dram_off) = Self::paddr_to_dram_offset(self.dma_paddr) else {
            self.dma_status = VIRTIO_BLK_S_IOERR as u32;
            return;
        };
        if disk_off.checked_add(SECTOR_SIZE).map_or(true, |e| e > self.disk.len()) {
            self.dma_status = VIRTIO_BLK_S_IOERR as u32;
            return;
        }
        match cmd {
            1 => {
                if let Some(dst) = dram.slice_mut(dram_off, SECTOR_SIZE) {
                    dst.copy_from_slice(&self.disk[disk_off..disk_off + SECTOR_SIZE]);
                    self.dma_status = VIRTIO_BLK_S_OK as u32;
                    self.interrupt_status |= VIRTIO_INT_USED_RING;
                    self.processed_count += 1;
                } else {
                    self.dma_status = VIRTIO_BLK_S_IOERR as u32;
                }
            }
            2 => {
                if let Some(src) = dram.slice(dram_off, SECTOR_SIZE) {
                    self.disk[disk_off..disk_off + SECTOR_SIZE].copy_from_slice(src);
                    self.dma_status = VIRTIO_BLK_S_OK as u32;
                    self.interrupt_status |= VIRTIO_INT_USED_RING;
                    self.processed_count += 1;
                } else {
                    self.dma_status = VIRTIO_BLK_S_IOERR as u32;
                }
            }
            _ => {
                self.dma_status = VIRTIO_BLK_S_UNSUPP as u32;
            }
        }
    }

    /// Processes all pending descriptor chains in the Available Ring against `dram`,
    /// executing `VIRTIO_BLK_T_IN (0)` reads and `VIRTIO_BLK_T_OUT (1)` writes, updating
    /// the Used Ring, and asserting `InterruptStatus` bit 0 (`VIRTIO_INT_USED_RING`).
    pub fn process_queues(&mut self, dram: &mut Dram) {
        self.notify_pending = false;
        if self.dma_cmd != 0 {
            self.process_direct_dma(dram);
        }

        let qsize = self.queue_num as u16;
        if qsize == 0 || qsize > VIRTIO_QUEUE_NUM_MAX as u16 {
            return;
        }
        let Some((desc_base, avail_base, used_base)) = self.resolve_queue_addrs() else {
            return;
        };
        let Some(avail_off) = Self::paddr_to_dram_offset(avail_base) else {
            return;
        };
        let Some(used_off) = Self::paddr_to_dram_offset(used_base) else {
            return;
        };
        let Ok(avail_idx) = dram.read16(avail_off + 2) else {
            return;
        };

        let mut completed_any = false;
        let mut guard = 0usize;
        while self.last_avail_idx != avail_idx && guard < (qsize as usize) * 2 {
            guard += 1;
            let ring_slot = (self.last_avail_idx % qsize) as usize;
            let Ok(head_idx) = dram.read16(avail_off + 4 + ring_slot * 2) else {
                break;
            };
            self.last_avail_idx = self.last_avail_idx.wrapping_add(1);
            if head_idx >= qsize {
                continue;
            }

            // Collect chained descriptors (guarded against cycles)
            let mut chain = Vec::with_capacity(4);
            let mut visited = [false; VIRTIO_QUEUE_NUM_MAX as usize];
            let mut curr = head_idx;
            let mut valid_chain = false;
            for _ in 0..qsize {
                let idx = curr as usize;
                if visited[idx] {
                    break;
                }
                visited[idx] = true;
                let Some(d) = Self::read_desc(dram, desc_base, curr) else {
                    break;
                };
                let has_next = (d.flags & VIRTQ_DESC_F_NEXT) != 0;
                let next_idx = d.next;
                chain.push(d);
                if !has_next {
                    valid_chain = true;
                    break;
                }
                if next_idx >= qsize {
                    break;
                }
                curr = next_idx;
            }
            if !valid_chain || chain.len() < 2 {
                continue;
            }

            let hdr_desc = chain[0];
            let status_desc = chain[chain.len() - 1];
            let data_descs = &chain[1..chain.len() - 1];

            let mut status_code = VIRTIO_BLK_S_OK;
            let mut written_bytes = 0u32;

            // Parse 16-byte request header from descriptor 0
            let hdr_parsed = Self::paddr_to_dram_offset(hdr_desc.addr).and_then(|off| {
                if hdr_desc.len < 16 {
                    return None;
                }
                let req_type = dram.read32(off).ok()?;
                let sector = dram.read64(off + 8).ok()?;
                Some((req_type, sector))
            });

            if let Some((req_type, sector)) = hdr_parsed {
                let mut disk_offset_opt = (sector as usize).checked_mul(SECTOR_SIZE);
                match req_type {
                    VIRTIO_BLK_T_IN => {
                        for d in data_descs {
                            let len = d.len as usize;
                            if (d.flags & VIRTQ_DESC_F_WRITE) == 0 {
                                status_code = VIRTIO_BLK_S_IOERR;
                                break;
                            }
                            let Some(disk_off) = disk_offset_opt else {
                                status_code = VIRTIO_BLK_S_IOERR;
                                break;
                            };
                            let Some(disk_end) = disk_off.checked_add(len) else {
                                status_code = VIRTIO_BLK_S_IOERR;
                                break;
                            };
                            let Some(dram_off) = Self::paddr_to_dram_offset(d.addr) else {
                                status_code = VIRTIO_BLK_S_IOERR;
                                break;
                            };
                            if disk_end > self.disk.len() {
                                status_code = VIRTIO_BLK_S_IOERR;
                                break;
                            }
                            if let Some(dst) = dram.slice_mut(dram_off, len) {
                                dst.copy_from_slice(&self.disk[disk_off..disk_end]);
                                written_bytes = written_bytes.saturating_add(d.len);
                                disk_offset_opt = Some(disk_end);
                            } else {
                                status_code = VIRTIO_BLK_S_IOERR;
                                break;
                            }
                        }
                    }
                    VIRTIO_BLK_T_OUT => {
                        for d in data_descs {
                            let len = d.len as usize;
                            if (d.flags & VIRTQ_DESC_F_WRITE) != 0 {
                                status_code = VIRTIO_BLK_S_IOERR;
                                break;
                            }
                            let Some(disk_off) = disk_offset_opt else {
                                status_code = VIRTIO_BLK_S_IOERR;
                                break;
                            };
                            let Some(disk_end) = disk_off.checked_add(len) else {
                                status_code = VIRTIO_BLK_S_IOERR;
                                break;
                            };
                            let Some(dram_off) = Self::paddr_to_dram_offset(d.addr) else {
                                status_code = VIRTIO_BLK_S_IOERR;
                                break;
                            };
                            if disk_end > self.disk.len() {
                                status_code = VIRTIO_BLK_S_IOERR;
                                break;
                            }
                            if let Some(src) = dram.slice(dram_off, len) {
                                self.disk[disk_off..disk_end].copy_from_slice(src);
                                disk_offset_opt = Some(disk_end);
                            } else {
                                status_code = VIRTIO_BLK_S_IOERR;
                                break;
                            }
                        }
                    }
                    VIRTIO_BLK_T_FLUSH => {
                        status_code = VIRTIO_BLK_S_OK;
                    }
                    _ => {
                        status_code = VIRTIO_BLK_S_UNSUPP;
                    }
                }
            } else {
                status_code = VIRTIO_BLK_S_IOERR;
            }

            // Write final 1-byte completion status into last descriptor
            if (status_desc.flags & VIRTQ_DESC_F_WRITE) != 0 && status_desc.len >= 1 {
                if let Some(st_off) = Self::paddr_to_dram_offset(status_desc.addr) {
                    if dram.write8(st_off, status_code).is_ok() {
                        written_bytes = written_bytes.saturating_add(1);
                    }
                }
            }

            // Publish Used Ring entry: ring[used_idx % qsize] = { id: head_idx, len: written_bytes }
            if let Ok(used_idx) = dram.read16(used_off + 2) {
                let used_slot = (used_idx % qsize) as usize;
                let elem_off = used_off + 4 + used_slot * 8;
                if dram.write32(elem_off, head_idx as u32).is_ok()
                    && dram.write32(elem_off + 4, written_bytes).is_ok()
                    && dram.write16(used_off + 2, used_idx.wrapping_add(1)).is_ok()
                {
                    completed_any = true;
                    self.processed_count += 1;
                }
            }
        }

        if completed_any {
            self.interrupt_status |= VIRTIO_INT_USED_RING;
        }
    }
}
