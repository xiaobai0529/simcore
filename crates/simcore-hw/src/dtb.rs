//! Flattened Device Tree (`.dtb`) v17 Binary Generator & Validator (`dtb.rs`).
//!
//! Produces a standards-compliant big-endian Devicetree Blob (`0xd00dfeed` magic, version `17`,
//! last compatible version `16`) describing the QEMU-`virt` compatible SimCore machine:
//! - Hart 0 `rv64imac_zba_zbb_zbs_zicond_zicsr_zifencei_sstc` CPU with `riscv,sv39` MMU and `riscv,cpu-intc`
//! - Main physical memory (`memory@<dram_base>`)
//! - `/chosen` node carrying kernel `bootargs` and `stdout-path`
//! - `/soc` simple-bus containing `rtc@101000`, `clint@2000000`, `plic@c000000`, `serial@10000000`, `virtio_mmio@10001000`, and `virtio_mmio@10002000`

use crate::{
    CLINT_BASE, CLINT_SIZE, PLIC_BASE, PLIC_SIZE, RTC_BASE, RTC_IRQ, RTC_SIZE, UART0_BASE,
    UART0_IRQ, UART0_SIZE, VIRTIO0_BASE, VIRTIO0_IRQ, VIRTIO0_SIZE, VIRTIO1_BASE, VIRTIO1_IRQ,
    VIRTIO1_SIZE,
};

/// Big-endian Flattened Device Tree magic number (`0xd00dfeed`).
pub const FDT_MAGIC: u32 = 0xd00d_feed;
/// FDT format version generated (`17`).
pub const FDT_VERSION: u32 = 17;
/// FDT last backward-compatible format version (`16`).
pub const FDT_LAST_COMP_VERSION: u32 = 16;

/// Structure token: start of a device tree node.
pub const FDT_BEGIN_NODE: u32 = 0x0000_0001;
/// Structure token: end of a device tree node.
pub const FDT_END_NODE: u32 = 0x0000_0002;
/// Structure token: key-value property within the current node.
pub const FDT_PROP: u32 = 0x0000_0003;
/// Structure token: no-op padding token.
pub const FDT_NOP: u32 = 0x0000_0004;
/// Structure token: end of the structure block.
pub const FDT_END: u32 = 0x0000_0009;

/// Parsed 40-byte big-endian Flattened Device Tree (`fdt_header`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FdtHeader {
    /// Magic signature (`0xd00dfeed`).
    pub magic: u32,
    /// Total size in bytes of the devicetree data structure.
    pub totalsize: u32,
    /// Offset in bytes of the structure block from the beginning of the header.
    pub off_dt_struct: u32,
    /// Offset in bytes of the strings block from the beginning of the header.
    pub off_dt_strings: u32,
    /// Offset in bytes of the memory reservation block (`8`-byte aligned).
    pub off_mem_rsvmap: u32,
    /// FDT version (`17`).
    pub version: u32,
    /// Lowest compatible FDT version (`16`).
    pub last_comp_version: u32,
    /// Physical ID of the boot CPU (`0`).
    pub boot_cpuid_phys: u32,
    /// Length in bytes of the strings block.
    pub size_dt_strings: u32,
    /// Length in bytes of the structure block.
    pub size_dt_struct: u32,
}

struct FdtBuilder {
    dt_struct: Vec<u8>,
    dt_strings: Vec<u8>,
    string_offsets: Vec<(String, u32)>,
}

impl FdtBuilder {
    fn new() -> Self {
        Self {
            dt_struct: Vec::with_capacity(1024),
            dt_strings: Vec::with_capacity(256),
            string_offsets: Vec::new(),
        }
    }

    fn push_be_u32(&mut self, val: u32) {
        self.dt_struct.extend_from_slice(&val.to_be_bytes());
    }

    fn pad_struct_4(&mut self) {
        while (self.dt_struct.len() & 3) != 0 {
            self.dt_struct.push(0);
        }
    }

    fn intern_string(&mut self, name: &str) -> u32 {
        for (existing, off) in &self.string_offsets {
            if existing == name {
                return *off;
            }
        }
        let off = self.dt_strings.len() as u32;
        self.dt_strings.extend_from_slice(name.as_bytes());
        self.dt_strings.push(0);
        self.string_offsets.push((name.to_string(), off));
        off
    }

    fn begin_node(&mut self, name: &str) {
        self.push_be_u32(FDT_BEGIN_NODE);
        self.dt_struct.extend_from_slice(name.as_bytes());
        self.dt_struct.push(0);
        self.pad_struct_4();
    }

    fn end_node(&mut self) {
        self.push_be_u32(FDT_END_NODE);
    }

    fn prop_bytes(&mut self, name: &str, data: &[u8]) {
        let nameoff = self.intern_string(name);
        self.push_be_u32(FDT_PROP);
        self.push_be_u32(data.len() as u32);
        self.push_be_u32(nameoff);
        self.dt_struct.extend_from_slice(data);
        self.pad_struct_4();
    }

    fn prop_empty(&mut self, name: &str) {
        self.prop_bytes(name, &[]);
    }

    fn prop_u32(&mut self, name: &str, val: u32) {
        self.prop_bytes(name, &val.to_be_bytes());
    }

    fn prop_cells(&mut self, name: &str, cells: &[u32]) {
        let mut buf = Vec::with_capacity(cells.len() * 4);
        for &c in cells {
            buf.extend_from_slice(&c.to_be_bytes());
        }
        self.prop_bytes(name, &buf);
    }

    fn prop_reg64(&mut self, base: u64, size: u64) {
        self.prop_cells(
            "reg",
            &[
                (base >> 32) as u32,
                base as u32,
                (size >> 32) as u32,
                size as u32,
            ],
        );
    }

    fn prop_str(&mut self, name: &str, s: &str) {
        let mut bytes = Vec::with_capacity(s.len() + 1);
        bytes.extend_from_slice(s.as_bytes());
        bytes.push(0);
        self.prop_bytes(name, &bytes);
    }

    fn prop_str_list(&mut self, name: &str, items: &[&str]) {
        let mut bytes = Vec::new();
        for item in items {
            bytes.extend_from_slice(item.as_bytes());
            bytes.push(0);
        }
        self.prop_bytes(name, &bytes);
    }

    fn finish(mut self) -> Vec<u8> {
        self.push_be_u32(FDT_END);

        let header_size = 40usize;
        let rsvmap_size = 16usize; // Single terminating (0u64, 0u64) entry, 8-byte aligned at 0x28
        let off_mem_rsvmap = header_size as u32;
        let off_dt_struct = (header_size + rsvmap_size) as u32;
        let size_dt_struct = self.dt_struct.len() as u32;
        let off_dt_strings = off_dt_struct + size_dt_struct;
        let size_dt_strings = self.dt_strings.len() as u32;
        let totalsize = off_dt_strings + size_dt_strings;

        let mut blob = Vec::with_capacity(totalsize as usize);
        blob.extend_from_slice(&FDT_MAGIC.to_be_bytes());
        blob.extend_from_slice(&totalsize.to_be_bytes());
        blob.extend_from_slice(&off_dt_struct.to_be_bytes());
        blob.extend_from_slice(&off_dt_strings.to_be_bytes());
        blob.extend_from_slice(&off_mem_rsvmap.to_be_bytes());
        blob.extend_from_slice(&FDT_VERSION.to_be_bytes());
        blob.extend_from_slice(&FDT_LAST_COMP_VERSION.to_be_bytes());
        blob.extend_from_slice(&0u32.to_be_bytes()); // boot_cpuid_phys = 0
        blob.extend_from_slice(&size_dt_strings.to_be_bytes());
        blob.extend_from_slice(&size_dt_struct.to_be_bytes());

        // Memory reservation block: 16 zero bytes (address = 0, size = 0)
        blob.extend_from_slice(&[0u8; 16]);
        blob.extend_from_slice(&self.dt_struct);
        blob.extend_from_slice(&self.dt_strings);
        blob
    }
}

/// Builds a valid big-endian Flattened Device Tree (`.dtb`, FDT v17) describing the SimCore
/// single-hart QEMU-`virt` compatible RV64IMAC + Sv39 machine, memory region, CLINT, PLIC, UART0, and VirtIO0.
pub fn build_virt_dtb(dram_base: u64, dram_size: u64, bootargs: &str) -> Vec<u8> {
    build_virt_dtb_smp(dram_base, dram_size, 1, bootargs)
}

/// Builds a valid big-endian Flattened Device Tree (`.dtb`, FDT v17) for `num_harts` (`1..=8`) SMP cores.
pub fn build_virt_dtb_smp(
    dram_base: u64,
    dram_size: u64,
    num_harts: usize,
    bootargs: &str,
) -> Vec<u8> {
    let harts = num_harts.clamp(1, 8);
    let plic_phandle: u32 = (harts as u32) * 2 + 1;

    let mut b = FdtBuilder::new();

    // Root node `/`
    b.begin_node("");
    b.prop_u32("#address-cells", 2);
    b.prop_u32("#size-cells", 2);
    b.prop_str_list("compatible", &["riscv-virtio", "simcore,virt"]);
    b.prop_str("model", "riscv-virtio,simcore");

    // `/chosen`
    b.begin_node("chosen");
    b.prop_str("bootargs", bootargs);
    b.prop_str("stdout-path", "/soc/serial@10000000");
    b.end_node();

    // `/memory@<dram_base>`
    let mem_node_name = format!("memory@{dram_base:x}");
    b.begin_node(&mem_node_name);
    b.prop_str("device_type", "memory");
    b.prop_reg64(dram_base, dram_size);
    b.end_node();

    // `/cpus`
    b.begin_node("cpus");
    b.prop_u32("#address-cells", 1);
    b.prop_u32("#size-cells", 0);
    b.prop_u32("timebase-frequency", 10_000_000);

    let mut clint_irqs = Vec::with_capacity(harts * 4);
    let mut plic_irqs = Vec::with_capacity(harts * 4);

    for hart in 0..harts {
        let cpu_phandle = (hart as u32) * 2 + 1;
        let intc_phandle = (hart as u32) * 2 + 2;

        b.begin_node(&format!("cpu@{hart}"));
        b.prop_u32("phandle", cpu_phandle);
        b.prop_str("device_type", "cpu");
        b.prop_u32("reg", hart as u32);
        b.prop_str("status", "okay");
        b.prop_str("compatible", "riscv");
        b.prop_str(
            "riscv,isa",
            "rv64imac_zba_zbb_zbs_zicond_zicsr_zifencei_sstc",
        );
        b.prop_str("mmu-type", "riscv,sv39");

        b.begin_node("interrupt-controller");
        b.prop_u32("#interrupt-cells", 1);
        b.prop_empty("interrupt-controller");
        b.prop_str("compatible", "riscv,cpu-intc");
        b.prop_u32("phandle", intc_phandle);
        b.end_node();

        b.end_node(); // end cpu@hart

        clint_irqs.extend_from_slice(&[intc_phandle, 3, intc_phandle, 7]);
        plic_irqs.extend_from_slice(&[intc_phandle, 11, intc_phandle, 9]);
    }
    b.end_node(); // end cpus

    // `/soc`
    b.begin_node("soc");
    b.prop_u32("#address-cells", 2);
    b.prop_u32("#size-cells", 2);
    b.prop_str("compatible", "simple-bus");
    b.prop_empty("ranges");

    // `/soc/rtc@101000`
    b.begin_node(&format!("rtc@{RTC_BASE:x}"));
    b.prop_str("compatible", "google,goldfish-rtc");
    b.prop_reg64(RTC_BASE, RTC_SIZE);
    b.prop_u32("interrupt-parent", plic_phandle);
    b.prop_u32("interrupts", RTC_IRQ);
    b.end_node();

    // `/soc/clint@2000000`
    b.begin_node(&format!("clint@{CLINT_BASE:x}"));
    b.prop_str("compatible", "riscv,clint0");
    b.prop_reg64(CLINT_BASE, CLINT_SIZE);
    b.prop_cells("interrupts-extended", &clint_irqs);
    b.end_node();

    // `/soc/plic@c000000`
    b.begin_node(&format!("plic@{PLIC_BASE:x}"));
    b.prop_u32("phandle", plic_phandle);
    b.prop_u32("#interrupt-cells", 1);
    b.prop_empty("interrupt-controller");
    b.prop_str("compatible", "riscv,plic0");
    b.prop_u32("riscv,ndev", 31);
    b.prop_reg64(PLIC_BASE, PLIC_SIZE);
    b.prop_cells("interrupts-extended", &plic_irqs);
    b.end_node();

    // `/soc/serial@10000000`
    b.begin_node(&format!("serial@{UART0_BASE:x}"));
    b.prop_str("compatible", "ns16550a");
    b.prop_reg64(UART0_BASE, UART0_SIZE);
    b.prop_u32("clock-frequency", 3_686_400);
    b.prop_u32("interrupt-parent", plic_phandle);
    b.prop_u32("interrupts", UART0_IRQ);
    b.end_node();

    // `/soc/virtio_mmio@10001000` (VirtIO0 Block)
    b.begin_node(&format!("virtio_mmio@{VIRTIO0_BASE:x}"));
    b.prop_str("compatible", "virtio,mmio");
    b.prop_reg64(VIRTIO0_BASE, VIRTIO0_SIZE);
    b.prop_u32("interrupt-parent", plic_phandle);
    b.prop_u32("interrupts", VIRTIO0_IRQ);
    b.end_node();

    // `/soc/virtio_mmio@10002000` (VirtIO1 Entropy / RNG)
    b.begin_node(&format!("virtio_mmio@{VIRTIO1_BASE:x}"));
    b.prop_str("compatible", "virtio,mmio");
    b.prop_reg64(VIRTIO1_BASE, VIRTIO1_SIZE);
    b.prop_u32("interrupt-parent", plic_phandle);
    b.prop_u32("interrupts", VIRTIO1_IRQ);
    b.end_node();

    b.end_node(); // end soc
    b.end_node(); // end root `/`

    b.finish()
}

fn read_be_u32(buf: &[u8], off: usize) -> Result<u32, String> {
    let slice = buf
        .get(off..off + 4)
        .ok_or_else(|| format!("DTB truncated reading u32 at offset {off}"))?;
    Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Parses and validates the 40-byte big-endian [`FdtHeader`] from a `.dtb` binary slice.
pub fn parse_fdt_header(dtb: &[u8]) -> Result<FdtHeader, String> {
    if dtb.len() < 40 {
        return Err(format!("DTB buffer too small ({} < 40 bytes)", dtb.len()));
    }
    let header = FdtHeader {
        magic: read_be_u32(dtb, 0)?,
        totalsize: read_be_u32(dtb, 4)?,
        off_dt_struct: read_be_u32(dtb, 8)?,
        off_dt_strings: read_be_u32(dtb, 12)?,
        off_mem_rsvmap: read_be_u32(dtb, 16)?,
        version: read_be_u32(dtb, 20)?,
        last_comp_version: read_be_u32(dtb, 24)?,
        boot_cpuid_phys: read_be_u32(dtb, 28)?,
        size_dt_strings: read_be_u32(dtb, 32)?,
        size_dt_struct: read_be_u32(dtb, 36)?,
    };
    if header.magic != FDT_MAGIC {
        return Err(format!(
            "Invalid FDT magic: expected 0x{FDT_MAGIC:08x}, got 0x{:08x}",
            header.magic
        ));
    }
    if header.totalsize as usize != dtb.len() {
        return Err(format!(
            "FDT totalsize mismatch: header={} vs buffer={}",
            header.totalsize,
            dtb.len()
        ));
    }
    if header.version < header.last_comp_version {
        return Err(format!(
            "Invalid FDT version: {} < last_comp_version {}",
            header.version, header.last_comp_version
        ));
    }
    if header.off_mem_rsvmap < 40 || header.off_dt_struct < 40 || header.off_dt_strings < 40 {
        return Err("FDT block offset overlaps 40-byte header".to_string());
    }
    if (header.off_dt_struct % 4) != 0 {
        return Err(format!(
            "FDT off_dt_struct (0x{:x}) is not 4-byte aligned",
            header.off_dt_struct
        ));
    }
    if (header.off_mem_rsvmap % 8) != 0 {
        return Err(format!(
            "FDT off_mem_rsvmap (0x{:x}) is not 8-byte aligned",
            header.off_mem_rsvmap
        ));
    }
    let rsv_end = (header.off_mem_rsvmap as usize)
        .checked_add(16)
        .ok_or_else(|| "FDT mem_rsvmap offset overflow".to_string())?;
    if rsv_end > dtb.len() {
        return Err("FDT mem_rsvmap extends past totalsize".to_string());
    }
    Ok(header)
}

/// Parsed FDT header, discovered node paths, and `(node_path, property_name)` pairs.
pub type FdtValidationResult = (FdtHeader, Vec<String>, Vec<(String, String)>);

/// Walks and validates the entire FDT v17 structure block and strings block,
/// returning `(header, discovered_node_paths, discovered_properties)`.
pub fn validate_fdt(dtb: &[u8]) -> Result<FdtValidationResult, String> {
    let hdr = parse_fdt_header(dtb)?;
    let struct_start = hdr.off_dt_struct as usize;
    let struct_end = struct_start
        .checked_add(hdr.size_dt_struct as usize)
        .ok_or_else(|| "FDT structure block overflow".to_string())?;
    let strings_start = hdr.off_dt_strings as usize;
    let strings_end = strings_start
        .checked_add(hdr.size_dt_strings as usize)
        .ok_or_else(|| "FDT strings block overflow".to_string())?;

    if struct_end > dtb.len() || strings_end > dtb.len() {
        return Err("FDT block extends past totalsize".to_string());
    }

    let struct_buf = &dtb[struct_start..struct_end];
    let strings_buf = &dtb[strings_start..strings_end];

    let mut pos = 0usize;
    let mut stack: Vec<String> = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    let mut props: Vec<(String, String)> = Vec::new();
    let mut saw_end = false;

    while pos < struct_buf.len() {
        let token = read_be_u32(struct_buf, pos)?;
        pos += 4;
        match token {
            FDT_BEGIN_NODE => {
                if stack.is_empty() && !paths.is_empty() {
                    return Err("Multiple root nodes in FDT structure block".to_string());
                }
                let nul_rel = struct_buf[pos..]
                    .iter()
                    .position(|&b| b == 0)
                    .ok_or_else(|| "Unterminated node name in FDT_BEGIN_NODE".to_string())?;
                let name = std::str::from_utf8(&struct_buf[pos..pos + nul_rel])
                    .map_err(|e| format!("Invalid UTF-8 node name: {e}"))?;
                pos = pos
                    .checked_add(nul_rel + 1)
                    .and_then(|p| p.checked_add(3))
                    .ok_or_else(|| "FDT_BEGIN_NODE offset overflow".to_string())?
                    & !3;

                let full_path = if stack.is_empty() {
                    "/".to_string()
                } else if stack.len() == 1 && stack[0] == "/" {
                    format!("/{name}")
                } else {
                    format!("{}/{name}", stack.last().unwrap())
                };
                paths.push(full_path.clone());
                stack.push(full_path);
            }
            FDT_END_NODE => {
                if stack.pop().is_none() {
                    return Err("Unbalanced FDT_END_NODE".to_string());
                }
            }
            FDT_PROP => {
                if stack.is_empty() {
                    return Err("FDT_PROP outside of any node".to_string());
                }
                let len = read_be_u32(struct_buf, pos)? as usize;
                let nameoff = read_be_u32(struct_buf, pos + 4)? as usize;
                pos += 8;
                let payload_end = pos
                    .checked_add(len)
                    .ok_or_else(|| "FDT_PROP length overflow".to_string())?;
                if payload_end > struct_buf.len() {
                    return Err("FDT_PROP payload out of bounds".to_string());
                }
                if nameoff >= strings_buf.len() {
                    return Err(format!("FDT_PROP nameoff {nameoff} out of strings bounds"));
                }
                let nul_rel = strings_buf[nameoff..]
                    .iter()
                    .position(|&b| b == 0)
                    .ok_or_else(|| "Unterminated string in FDT strings block".to_string())?;
                let prop_name = std::str::from_utf8(&strings_buf[nameoff..nameoff + nul_rel])
                    .map_err(|e| format!("Invalid UTF-8 prop name: {e}"))?
                    .to_string();
                let node_path = stack.last().cloned().unwrap_or_default();
                props.push((node_path, prop_name));
                pos = payload_end
                    .checked_add(3)
                    .ok_or_else(|| "FDT_PROP alignment overflow".to_string())?
                    & !3;
            }
            FDT_NOP => {}
            FDT_END => {
                saw_end = true;
                break;
            }
            other => {
                return Err(format!("Unknown FDT token 0x{other:08x} at +{pos}"));
            }
        }
    }

    if !saw_end {
        return Err("Missing FDT_END token".to_string());
    }
    if !stack.is_empty() {
        return Err(format!("Unclosed FDT nodes remaining: {stack:?}"));
    }
    Ok((hdr, paths, props))
}
