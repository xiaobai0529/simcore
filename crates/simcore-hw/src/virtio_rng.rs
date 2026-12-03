//! VirtIO-MMIO v2 Hardware Entropy / Random Number Generator Device (`virtio_rng.rs`).
//!
//! Mapped at [`VIRTIO1_BASE`](crate::VIRTIO1_BASE) (`0x1000_2000`, size `0x1000`) with PLIC IRQ
//! [`VIRTIO1_IRQ`](crate::VIRTIO1_IRQ) (`2`). Implements the OASIS VirtIO 1.0/1.2 Entropy Device
//! (`MagicValue = 0x74726976`, `Version = 2`, `DeviceID = 4`, `VendorID = 0x554d4551`,
//! `QueueNumMax = 64`), filling `VIRTQ_DESC_F_WRITE` descriptor chains in [`Dram`] on `QueueNotify`,
//! plus a convenient direct read aperture at `+0x100` (`Config` space) returning deterministic
//! SplitMix64 entropy words.
//!
//! Backed by a seedable **SplitMix64** PRNG (default seed `0x5349_4D43_4F52_4531`, `"SIMCORE1"`)
//! so `DiffTest` lockstep verification and `Time-Travel` snapshot/replay remain 100% deterministic.

use crate::{
    Dram, VirtqDesc, DRAM_BASE, VIRTIO_INT_USED_RING, VIRTIO_MAGIC, VIRTIO_MMIO_CONFIG,
    VIRTIO_MMIO_CONFIG_GENERATION, VIRTIO_MMIO_DEVICE_FEATURES, VIRTIO_MMIO_DEVICE_FEATURES_SEL,
    VIRTIO_MMIO_DEVICE_ID, VIRTIO_MMIO_DRIVER_FEATURES, VIRTIO_MMIO_DRIVER_FEATURES_SEL,
    VIRTIO_MMIO_GUEST_PAGE_SIZE, VIRTIO_MMIO_INTERRUPT_ACK, VIRTIO_MMIO_INTERRUPT_STATUS,
    VIRTIO_MMIO_MAGIC_VALUE, VIRTIO_MMIO_QUEUE_ALIGN, VIRTIO_MMIO_QUEUE_DESC_HIGH,
    VIRTIO_MMIO_QUEUE_DESC_LOW, VIRTIO_MMIO_QUEUE_DEVICE_HIGH, VIRTIO_MMIO_QUEUE_DEVICE_LOW,
    VIRTIO_MMIO_QUEUE_DRIVER_HIGH, VIRTIO_MMIO_QUEUE_DRIVER_LOW, VIRTIO_MMIO_QUEUE_NOTIFY,
    VIRTIO_MMIO_QUEUE_NUM, VIRTIO_MMIO_QUEUE_NUM_MAX, VIRTIO_MMIO_QUEUE_PFN,
    VIRTIO_MMIO_QUEUE_READY, VIRTIO_MMIO_QUEUE_SEL, VIRTIO_MMIO_STATUS, VIRTIO_MMIO_VENDOR_ID,
    VIRTIO_MMIO_VERSION, VIRTIO_VENDOR_ID, VIRTIO_VERSION, VIRTQ_DESC_F_NEXT, VIRTQ_DESC_F_WRITE,
};

/// VirtIO device ID for an Entropy / Hardware RNG source (`4`).
pub const VIRTIO_DEV_RNG: u32 = 4;
/// Maximum number of descriptors supported by `VirtioRng` `requestq` (`64`).
pub const VIRTIO_RNG_QUEUE_NUM_MAX: u32 = 64;
/// Default deterministic SplitMix64 seed (`"SIMCORE1"` = `0x5349_4D43_4F52_4531`).
pub const DEFAULT_RNG_SEED: u64 = 0x5349_4D43_4F52_4531;

#[inline]
fn splitmix64_step(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[inline]
fn splitmix64_peek(mut state: u64) -> u64 {
    splitmix64_step(&mut state)
}

/// VirtIO-MMIO v2 Entropy (`virtio-rng`) controller with deterministic SplitMix64 PRNG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtioRng {
    initial_seed: u64,
    prng_state: u64,
    entropy_buf: [u8; 8],
    entropy_pos: usize,
    bytes_generated: u64,
    processed_count: u64,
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
}

impl Default for VirtioRng {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtioRng {
    /// Creates a `VirtioRng` seeded with [`DEFAULT_RNG_SEED`] (`0x5349_4D43_4F52_4531`).
    pub fn new() -> Self {
        Self::with_seed(DEFAULT_RNG_SEED)
    }

    /// Creates a `VirtioRng` initialized with an explicit deterministic `seed`.
    pub fn with_seed(seed: u64) -> Self {
        Self {
            initial_seed: seed,
            prng_state: seed,
            entropy_buf: [0u8; 8],
            entropy_pos: 8,
            bytes_generated: 0,
            processed_count: 0,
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
        }
    }

    /// Full hardware reset: restores PRNG state back to `initial_seed`, zeroes `bytes_generated`,
    /// and resets all VirtIO-MMIO registers & queue pointers.
    pub fn reset(&mut self) {
        *self = Self::with_seed(self.initial_seed);
    }

    /// Reseeds the PRNG (updating `initial_seed` for future resets as well) and clears buffered bytes.
    pub fn set_seed(&mut self, seed: u64) {
        self.initial_seed = seed;
        self.prng_state = seed;
        self.entropy_buf = [0u8; 8];
        self.entropy_pos = 8;
        self.bytes_generated = 0;
    }

    /// Returns the configured initial seed of this RNG device.
    #[inline]
    pub fn seed(&self) -> u64 {
        self.initial_seed
    }

    /// Resets VirtIO-MMIO controller & Virtqueue state (`Status = 0` write) without rewinding PRNG entropy.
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
    }

    /// Returns the total number of entropy bytes delivered via Virtqueue DMA or Config reads.
    #[inline]
    pub fn bytes_generated(&self) -> u64 {
        self.bytes_generated
    }

    /// Returns the number of Virtqueue entropy requests completed so far.
    #[inline]
    pub fn requests_processed(&self) -> u64 {
        self.processed_count
    }

    /// Returns `true` when the VirtIO1 interrupt line (`VIRTIO1_IRQ = 2`) is asserted.
    #[inline]
    pub fn has_interrupt(&self) -> bool {
        (self.interrupt_status & 0x03) != 0
    }

    /// Consumes and returns whether a `QueueNotify` write requires `process_queues` execution.
    #[inline]
    pub fn take_notify_pending(&mut self) -> bool {
        let pending = self.notify_pending;
        self.notify_pending = false;
        pending
    }

    /// Fills `dst` with deterministic SplitMix64 entropy bytes and advances `bytes_generated`.
    pub fn fill_entropy(&mut self, dst: &mut [u8]) {
        for slot in dst.iter_mut() {
            if self.entropy_pos >= 8 {
                let word = splitmix64_step(&mut self.prng_state);
                self.entropy_buf = word.to_le_bytes();
                self.entropy_pos = 0;
            }
            *slot = self.entropy_buf[self.entropy_pos];
            self.entropy_pos += 1;
        }
        self.bytes_generated = self.bytes_generated.saturating_add(dst.len() as u64);
    }

    /// Draws one 8-bit entropy byte from the Config space (`+0x100..`).
    pub fn read_config_byte(&mut self) -> u8 {
        let mut b = [0u8; 1];
        self.fill_entropy(&mut b);
        b[0]
    }

    fn peek_entropy_u32(&self, config_word_idx: u64) -> u32 {
        // Reconstruct upcoming bytes without mutating `prng_state` or `bytes_generated`.
        let mut temp_state = self.prng_state;
        let mut temp_buf = self.entropy_buf;
        let mut temp_pos = self.entropy_pos;
        let skip = (config_word_idx.min(4) as usize) * 4;
        for _ in 0..skip {
            if temp_pos >= 8 {
                temp_buf = splitmix64_step(&mut temp_state).to_le_bytes();
                temp_pos = 0;
            }
            temp_pos += 1;
        }
        let mut out = [0u8; 4];
        for b in &mut out {
            if temp_pos >= 8 {
                temp_buf = splitmix64_peek(temp_state).to_le_bytes();
                let _ = splitmix64_step(&mut temp_state);
                temp_pos = 0;
            }
            *b = temp_buf[temp_pos];
            temp_pos += 1;
        }
        u32::from_le_bytes(out)
    }

    /// Side-effect-free 32-bit register inspection at `offset` (never advances PRNG state).
    pub fn peek_u32(&self, offset: u64) -> u32 {
        match offset {
            VIRTIO_MMIO_MAGIC_VALUE => VIRTIO_MAGIC,
            VIRTIO_MMIO_VERSION => VIRTIO_VERSION,
            VIRTIO_MMIO_DEVICE_ID => VIRTIO_DEV_RNG,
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
                    VIRTIO_RNG_QUEUE_NUM_MAX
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
            off if (VIRTIO_MMIO_CONFIG..VIRTIO_MMIO_CONFIG + 0x10).contains(&off) => {
                self.peek_entropy_u32((off - VIRTIO_MMIO_CONFIG) / 4)
            }
            _ => 0,
        }
    }

    /// Reads a 32-bit aligned VirtIO-MMIO register at `offset`.
    ///
    /// Reading `+0x100..+0x110` (`Config` space) draws a fresh 32-bit deterministic SplitMix64 word.
    pub fn read_u32(&mut self, offset: u64) -> u32 {
        if (VIRTIO_MMIO_CONFIG..VIRTIO_MMIO_CONFIG + 0x10).contains(&offset) {
            let mut out = [0u8; 4];
            self.fill_entropy(&mut out);
            return u32::from_le_bytes(out);
        }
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
                    self.queue_num = val.min(VIRTIO_RNG_QUEUE_NUM_MAX);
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
            VIRTIO_MMIO_QUEUE_DEVICE_HIGH if self.queue_sel == 0 => {
                self.used_addr = (self.used_addr & 0x0000_0000_FFFF_FFFF) | ((val as u64) << 32);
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

    /// Processes pending descriptor chains in `requestq` (queue 0), filling every
    /// `VIRTQ_DESC_F_WRITE` buffer in `dram` with deterministic SplitMix64 entropy,
    /// publishing Used Ring entries, and asserting `InterruptStatus` bit 0.
    pub fn process_queues(&mut self, dram: &mut Dram) {
        self.notify_pending = false;
        let qsize = self.queue_num as u16;
        if qsize == 0 || qsize > VIRTIO_RNG_QUEUE_NUM_MAX as u16 {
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
            let mut chain = Vec::with_capacity(2);
            let mut visited = [false; VIRTIO_RNG_QUEUE_NUM_MAX as usize];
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
            if !valid_chain || chain.is_empty() {
                continue;
            }

            let mut written_bytes = 0u32;
            for d in &chain {
                if (d.flags & VIRTQ_DESC_F_WRITE) == 0 {
                    continue;
                }
                let len = d.len as usize;
                let Some(dram_off) = Self::paddr_to_dram_offset(d.addr) else {
                    break;
                };
                if let Some(dst) = dram.slice_mut(dram_off, len) {
                    self.fill_entropy(dst);
                    written_bytes = written_bytes.saturating_add(d.len);
                } else {
                    break;
                }
            }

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
