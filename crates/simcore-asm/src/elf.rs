//! RISC-V 64 位 ELF（Executable and Linkable Format）构建器与解析加载器模块 / RV64 ELF64 Builder & Loader
//!
//! 本模块实现纯 Rust、零外部依赖的标准小端序 RISC-V 64 位 ELF（`EM_RISCV = 243`）双向工具链：
//! - [`build_elf64`]：将 [`AssembledProgram`] 打包为包含 `PT_LOAD` 程序头、节头表（`.text`/`.rodata`/`.data`/`.bss`）
//!   以及完整符号表（`.symtab` + `.strtab` + `.shstrtab`）的标准 `ET_EXEC` ELF64 可执行镜像，供 `simcore-trace`
//!   火焰图剖析器、GDB 远程调试桩与标准 `readelf`/`objdump` 直接解析。
//! - [`parse_elf64`]：解析任意 RV64 `ET_EXEC` 或 `ET_DYN` ELF64 二进制镜像（含 `simcore-asm` 产物及外部
//!   `riscv64-unknown-elf-gcc` / `clang` / `rustc` 编译的内核镜像），安全提取入口地址、`PT_LOAD` 内存段与符号表。

use std::fmt;

use crate::assembler::AssembledProgram;

/// ELF 魔数 `\x7FELF`。
pub const ELF_MAGIC: [u8; 4] = [0x7F, b'E', b'L', b'F'];
/// 64 位 ELF 类别标识（`ELFCLASS64`）。
pub const ELFCLASS64: u8 = 2;
/// 小端字节序标识（`ELFDATA2LSB`）。
pub const ELFDATA2LSB: u8 = 1;
/// 当前 ELF 版本号（`EV_CURRENT`）。
pub const EV_CURRENT: u8 = 1;

/// 可执行文件类型（`ET_EXEC`）。
pub const ET_EXEC: u16 = 2;
/// 位置无关可执行 / 共享目标文件类型（`ET_DYN`）。
pub const ET_DYN: u16 = 3;
/// RISC-V 架构机器码标识（`EM_RISCV = 243`）。
pub const EM_RISCV: u16 = 243;
/// RISC-V ELF 头部标志：包含 RVC 压缩扩展支持（`EF_RISCV_RVC`）。
pub const EF_RISCV_RVC: u32 = 0x0001;

/// 程序头类型：可加载内存段（`PT_LOAD`）。
pub const PT_LOAD: u32 = 1;

/// 段权限标志：可执行（Execute）。
pub const PF_X: u32 = 0x1;
/// 段权限标志：可写（Write）。
pub const PF_W: u32 = 0x2;
/// 段权限标志：可读（Read）。
pub const PF_R: u32 = 0x4;

const SHT_NULL: u32 = 0;
const SHT_PROGBITS: u32 = 1;
const SHT_SYMTAB: u32 = 2;
const SHT_STRTAB: u32 = 3;
const SHT_NOBITS: u32 = 8;
const SHT_DYNSYM: u32 = 11;

const SHF_WRITE: u64 = 0x1;
const SHF_ALLOC: u64 = 0x2;
const SHF_EXECINSTR: u64 = 0x4;

const STB_GLOBAL: u8 = 1;
const STT_NOTYPE: u8 = 0;
const STT_OBJECT: u8 = 1;
const STT_FUNC: u8 = 2;
const STT_SECTION: u8 = 3;
const STT_FILE: u8 = 4;

const SHN_ABS: u16 = 0xFFF1;

const ELF64_EHDR_SIZE: usize = 64;
const ELF64_PHDR_SIZE: usize = 56;
const ELF64_SHDR_SIZE: usize = 64;
const ELF64_SYM_SIZE: usize = 24;

/// 可加载内存段描述符（对应 ELF64 `PT_LOAD` 程序头）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadSegment {
    /// 段虚拟加载地址（Virtual Address，`p_vaddr`）
    pub vaddr: u64,
    /// 段物理加载地址（Physical Address，`p_paddr`）
    pub paddr: u64,
    /// 段在内存中占用的总字节长度（`memsz >= data.len() as u64`，超出部分按零初始化处理 `.bss`）
    pub memsz: u64,
    /// 段在镜像文件中的初始化字节载荷（`filesz = data.len()`）
    pub data: Vec<u8>,
    /// 段访问权限位掩码（[`PF_R`] | [`PF_W`] | [`PF_X`]）
    pub flags: u32,
}

impl LoadSegment {
    /// 返回文件初始化数据长度（`p_filesz`）。
    #[inline]
    pub fn filesz(&self) -> u64 {
        self.data.len() as u64
    }

    /// 判断该段是否具有可执行权限（`PF_X`）。
    #[inline]
    pub const fn is_exec(&self) -> bool {
        (self.flags & PF_X) != 0
    }

    /// 判断该段是否具有可写权限（`PF_W`）。
    #[inline]
    pub const fn is_write(&self) -> bool {
        (self.flags & PF_W) != 0
    }

    /// 判断该段是否具有可读权限（`PF_R`）。
    #[inline]
    pub const fn is_read(&self) -> bool {
        (self.flags & PF_R) != 0
    }
}

/// 汇编器与 ELF 符号表公共表项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsmSymbol {
    /// 符号名称（如 `"_start"`, `"trap_vector"`）
    pub name: String,
    /// 符号绑定的 64 位虚拟/物理地址（`st_value`）
    pub addr: u64,
    /// 符号覆盖的字节跨度（`st_size`，用于性能剖析与火焰图区间归属）
    pub size: u64,
}

/// 解析完成的 RV64 ELF64 可执行镜像。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedElf {
    /// 程序入口点地址（`e_entry`）
    pub entry: u64,
    /// 提取出的所有 `PT_LOAD` 可加载内存段
    pub segments: Vec<LoadSegment>,
    /// 从 `.symtab` / `.dynsym` 提取出的符号表
    pub symbols: Vec<AsmSymbol>,
}

impl LoadedElf {
    /// 按符号名精确查找符号地址。
    pub fn symbol_addr(&self, name: &str) -> Option<u64> {
        self.symbols.iter().find(|s| s.name == name).map(|s| s.addr)
    }

    /// 将所有位于 `base_addr` 及之后的加载段拍平为连续物理内存字节镜像（含段间与 `.bss` 零填充）。
    pub fn flat_binary(&self, base_addr: u64) -> Vec<u8> {
        flatten_segments(&self.segments, base_addr)
    }
}

/// ELF64 解析错误类型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElfError {
    /// 输入字节流被截断，不足以读取指定的 ELF 结构
    Truncated(&'static str),
    /// ELF 魔数不匹配（非 `\x7FELF`）
    InvalidMagic,
    /// 非 64 位 ELF 文件（`EI_CLASS != 2`）
    UnsupportedClass(u8),
    /// 非小端序 ELF 文件（`EI_DATA != 1`）
    UnsupportedEndian(u8),
    /// 不支持的 ELF 文件类型（仅支持 `ET_EXEC = 2` 与 `ET_DYN = 3`）
    UnsupportedType(u16),
    /// 目标机器架构不是 RISC-V（`e_machine != 243`）
    UnsupportedMachine(u16),
    /// `PT_LOAD` 程序头字段非法或偏移越界
    CorruptSegment(String),
    /// 节头表或符号表索引/偏移越界损坏
    CorruptSection(String),
}

impl fmt::Display for ElfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated(part) => write!(f, "truncated ELF64 binary while reading {part}"),
            Self::InvalidMagic => write!(f, "invalid ELF magic (expected 0x7F 'E' 'L' 'F')"),
            Self::UnsupportedClass(c) => {
                write!(f, "unsupported ELF class {c} (expected ELFCLASS64 = 2)")
            }
            Self::UnsupportedEndian(e) => {
                write!(f, "unsupported ELF endianness {e} (expected little-endian = 1)")
            }
            Self::UnsupportedType(t) => {
                write!(f, "unsupported ELF e_type {t} (expected ET_EXEC=2 or ET_DYN=3)")
            }
            Self::UnsupportedMachine(m) => {
                write!(f, "unsupported ELF e_machine {m} (expected EM_RISCV = 243)")
            }
            Self::CorruptSegment(msg) => write!(f, "corrupt ELF64 program header: {msg}"),
            Self::CorruptSection(msg) => write!(f, "corrupt ELF64 section/symbol table: {msg}"),
        }
    }
}

impl std::error::Error for ElfError {}

/// `flat_binary` 单次拍平分配的最大物理跨度上限（256 MiB），防止高地址稀疏 ELF 引发巨额内存分配。
pub const MAX_FLAT_BINARY_BYTES: u64 = 256 * 1024 * 1024;

fn resolve_flat_pbase(seg: &LoadSegment, base_addr: u64) -> Option<u64> {
    let limit = base_addr.saturating_add(MAX_FLAT_BINARY_BYTES);
    if seg.paddr >= base_addr && seg.paddr < limit {
        return Some(seg.paddr);
    }
    if seg.vaddr >= base_addr && seg.vaddr < limit {
        return Some(seg.vaddr);
    }
    // Normalize canonical Sv39 (`0xFFFF_FFC0_...`) and Sv48 (`0xFFFF_8000_...`) high-half kernel VAs
    for delta in [0xFFFF_FFC0_0000_0000u64, 0xFFFF_8000_0000_0000u64] {
        if seg.vaddr >= delta {
            let norm = seg.vaddr.wrapping_sub(delta);
            if norm >= base_addr && norm < limit {
                return Some(norm);
            }
        }
    }
    None
}

pub(crate) fn flatten_segments(segments: &[LoadSegment], base_addr: u64) -> Vec<u8> {
    let limit = base_addr.saturating_add(MAX_FLAT_BINARY_BYTES);
    let mut max_end = base_addr;
    for seg in segments {
        if let Some(pbase) = resolve_flat_pbase(seg, base_addr) {
            let span = seg.memsz.max(seg.data.len() as u64);
            let end = pbase.saturating_add(span).min(limit);
            max_end = max_end.max(end);
        }
    }
    let total_len = (max_end.saturating_sub(base_addr)) as usize;
    let mut flat = vec![0u8; total_len];
    for seg in segments {
        if let Some(pbase) = resolve_flat_pbase(seg, base_addr) {
            let off = (pbase - base_addr) as usize;
            if off < flat.len() {
                let copy_len = seg.data.len().min(flat.len() - off);
                flat[off..off + copy_len].copy_from_slice(&seg.data[..copy_len]);
            }
        }
    }
    flat
}

#[inline]
fn align_up_usize(val: usize, align: usize) -> usize {
    if align <= 1 {
        val
    } else {
        (val + align - 1) & !(align - 1)
    }
}

struct StrTabBuilder {
    bytes: Vec<u8>,
}

impl StrTabBuilder {
    fn new() -> Self {
        Self { bytes: vec![0u8] }
    }

    fn push(&mut self, s: &str) -> u32 {
        if s.is_empty() {
            return 0;
        }
        let offset = self.bytes.len() as u32;
        self.bytes.extend_from_slice(s.as_bytes());
        self.bytes.push(0);
        offset
    }
}

#[allow(clippy::too_many_arguments)]
fn push_shdr(
    out: &mut Vec<u8>,
    sh_name: u32,
    sh_type: u32,
    sh_flags: u64,
    sh_addr: u64,
    sh_offset: u64,
    sh_size: u64,
    sh_link: u32,
    sh_info: u32,
    sh_addralign: u64,
    sh_entsize: u64,
) {
    out.extend_from_slice(&sh_name.to_le_bytes());
    out.extend_from_slice(&sh_type.to_le_bytes());
    out.extend_from_slice(&sh_flags.to_le_bytes());
    out.extend_from_slice(&sh_addr.to_le_bytes());
    out.extend_from_slice(&sh_offset.to_le_bytes());
    out.extend_from_slice(&sh_size.to_le_bytes());
    out.extend_from_slice(&sh_link.to_le_bytes());
    out.extend_from_slice(&sh_info.to_le_bytes());
    out.extend_from_slice(&sh_addralign.to_le_bytes());
    out.extend_from_slice(&sh_entsize.to_le_bytes());
}

/// 将已汇编程序 [`AssembledProgram`] 构建为标准小端序 RV64 `ET_EXEC` ELF64 二进制字节流。
///
/// 生成的 ELF64 完整包含：
/// - 64 字节标准 `Elf64_Ehdr`（`e_machine = EM_RISCV = 243`）
/// - 与 `prog.segments` 一一对应的 `PT_LOAD` 程序头表
/// - 各加载段对应的节头（`.text` / `.rodata` / `.data` / `.bss`）
/// - `.symtab` 与 `.strtab` 符号表节，支持外部工具与 `simcore-trace` 直接按地址反查函数符号名
pub fn build_elf64(prog: &AssembledProgram) -> Vec<u8> {
    let phnum = prog.segments.len();
    let phoff = if phnum > 0 { ELF64_EHDR_SIZE as u64 } else { 0 };
    let after_phdrs = ELF64_EHDR_SIZE + phnum * ELF64_PHDR_SIZE;

    let mut body: Vec<u8> = vec![0u8; after_phdrs];
    let mut seg_file_offsets: Vec<u64> = Vec::with_capacity(phnum);

    for seg in &prog.segments {
        let aligned = align_up_usize(body.len(), 16);
        body.resize(aligned, 0);
        let file_off = body.len() as u64;
        seg_file_offsets.push(file_off);
        body.extend_from_slice(&seg.data);
    }

    // Build .strtab and .symtab
    let mut strtab = StrTabBuilder::new();
    let mut symtab_bytes = Vec::with_capacity((prog.symbols.len() + 1) * ELF64_SYM_SIZE);
    // Entry 0: STN_UNDEF
    symtab_bytes.extend_from_slice(&[0u8; ELF64_SYM_SIZE]);

    for sym in &prog.symbols {
        let st_name = strtab.push(&sym.name);
        let mut matched_sec: Option<(u16, bool)> = None;
        for (idx, seg) in prog.segments.iter().enumerate() {
            let span = seg.memsz.max(seg.data.len() as u64).max(1);
            if sym.addr >= seg.vaddr && sym.addr < seg.vaddr.saturating_add(span) {
                matched_sec = Some(((idx + 1) as u16, seg.is_exec()));
                break;
            }
        }
        let (st_shndx, st_type) = match matched_sec {
            Some((shndx, true)) => (shndx, STT_FUNC),
            Some((shndx, false)) => (shndx, STT_OBJECT),
            None => (SHN_ABS, STT_NOTYPE),
        };
        let st_info = (STB_GLOBAL << 4) | (st_type & 0x0F);

        symtab_bytes.extend_from_slice(&st_name.to_le_bytes());
        symtab_bytes.push(st_info);
        symtab_bytes.push(0); // st_other = STV_DEFAULT
        symtab_bytes.extend_from_slice(&st_shndx.to_le_bytes());
        symtab_bytes.extend_from_slice(&sym.addr.to_le_bytes());
        symtab_bytes.extend_from_slice(&sym.size.to_le_bytes());
    }

    // Build .shstrtab and section metadata
    let mut shstrtab = StrTabBuilder::new();
    let mut seg_sec_names: Vec<u32> = Vec::with_capacity(phnum);
    let mut text_seen = 0usize;
    let mut rodata_seen = 0usize;
    let mut data_seen = 0usize;
    let mut bss_seen = 0usize;

    for seg in &prog.segments {
        let sec_label = if seg.is_exec() {
            text_seen += 1;
            if text_seen == 1 {
                ".text".to_string()
            } else {
                format!(".text.{text_seen}")
            }
        } else if !seg.is_write() {
            rodata_seen += 1;
            if rodata_seen == 1 {
                ".rodata".to_string()
            } else {
                format!(".rodata.{rodata_seen}")
            }
        } else if seg.data.is_empty() && seg.memsz > 0 {
            bss_seen += 1;
            if bss_seen == 1 {
                ".bss".to_string()
            } else {
                format!(".bss.{bss_seen}")
            }
        } else {
            data_seen += 1;
            if data_seen == 1 {
                ".data".to_string()
            } else {
                format!(".data.{data_seen}")
            }
        };
        seg_sec_names.push(shstrtab.push(&sec_label));
    }

    let sh_name_symtab = shstrtab.push(".symtab");
    let sh_name_strtab = shstrtab.push(".strtab");
    let sh_name_shstrtab = shstrtab.push(".shstrtab");

    // Append .symtab, .strtab, .shstrtab into file body
    let symtab_off = align_up_usize(body.len(), 8);
    body.resize(symtab_off, 0);
    body.extend_from_slice(&symtab_bytes);

    let strtab_off = body.len();
    body.extend_from_slice(&strtab.bytes);

    let shstrtab_off = body.len();
    body.extend_from_slice(&shstrtab.bytes);

    // Section headers start 8-byte aligned
    let shoff = align_up_usize(body.len(), 8);
    body.resize(shoff, 0);

    // Section indices:
    // [0] NULL
    // [1..=phnum] segment sections
    // [phnum + 1] .symtab
    // [phnum + 2] .strtab
    // [phnum + 3] .shstrtab
    let symtab_shndx = phnum + 1;
    let strtab_shndx = phnum + 2;
    let shstrtab_shndx = phnum + 3;
    let shnum = phnum + 4;

    // [0] SHT_NULL
    push_shdr(&mut body, 0, SHT_NULL, 0, 0, 0, 0, 0, 0, 0, 0);

    // [1..=phnum] Loadable sections
    for (idx, seg) in prog.segments.iter().enumerate() {
        let is_nobits = seg.data.is_empty() && seg.memsz > 0;
        let sh_type = if is_nobits { SHT_NOBITS } else { SHT_PROGBITS };
        let mut sh_flags = SHF_ALLOC;
        if seg.is_write() {
            sh_flags |= SHF_WRITE;
        }
        if seg.is_exec() {
            sh_flags |= SHF_EXECINSTR;
        }
        let sh_size = if is_nobits {
            seg.memsz
        } else {
            seg.data.len() as u64
        };
        push_shdr(
            &mut body,
            seg_sec_names[idx],
            sh_type,
            sh_flags,
            seg.vaddr,
            seg_file_offsets[idx],
            sh_size,
            0,
            0,
            8,
            0,
        );
    }

    // .symtab (sh_link = .strtab index, sh_info = 1 since index 0 is local STN_UNDEF)
    let _ = symtab_shndx;
    push_shdr(
        &mut body,
        sh_name_symtab,
        SHT_SYMTAB,
        0,
        0,
        symtab_off as u64,
        symtab_bytes.len() as u64,
        strtab_shndx as u32,
        1,
        8,
        ELF64_SYM_SIZE as u64,
    );

    // .strtab
    push_shdr(
        &mut body,
        sh_name_strtab,
        SHT_STRTAB,
        0,
        0,
        strtab_off as u64,
        strtab.bytes.len() as u64,
        0,
        0,
        1,
        0,
    );

    // .shstrtab
    push_shdr(
        &mut body,
        sh_name_shstrtab,
        SHT_STRTAB,
        0,
        0,
        shstrtab_off as u64,
        shstrtab.bytes.len() as u64,
        0,
        0,
        1,
        0,
    );

    // Fill in Elf64_Ehdr at [0..64]
    let mut ehdr = [0u8; ELF64_EHDR_SIZE];
    ehdr[0..4].copy_from_slice(&ELF_MAGIC);
    ehdr[4] = ELFCLASS64;
    ehdr[5] = ELFDATA2LSB;
    ehdr[6] = EV_CURRENT;
    ehdr[7] = 0; // ELFOSABI_NONE
    ehdr[16..18].copy_from_slice(&ET_EXEC.to_le_bytes());
    ehdr[18..20].copy_from_slice(&EM_RISCV.to_le_bytes());
    ehdr[20..24].copy_from_slice(&1u32.to_le_bytes());
    ehdr[24..32].copy_from_slice(&prog.entry.to_le_bytes());
    ehdr[32..40].copy_from_slice(&phoff.to_le_bytes());
    ehdr[40..48].copy_from_slice(&(shoff as u64).to_le_bytes());
    ehdr[48..52].copy_from_slice(&EF_RISCV_RVC.to_le_bytes());
    ehdr[52..54].copy_from_slice(&(ELF64_EHDR_SIZE as u16).to_le_bytes());
    ehdr[54..56].copy_from_slice(&(ELF64_PHDR_SIZE as u16).to_le_bytes());
    ehdr[56..58].copy_from_slice(&(phnum as u16).to_le_bytes());
    ehdr[58..60].copy_from_slice(&(ELF64_SHDR_SIZE as u16).to_le_bytes());
    ehdr[60..62].copy_from_slice(&(shnum as u16).to_le_bytes());
    ehdr[62..64].copy_from_slice(&(shstrtab_shndx as u16).to_le_bytes());
    body[0..ELF64_EHDR_SIZE].copy_from_slice(&ehdr);

    // Fill in Elf64_Phdr table at [64..64 + phnum * 56]
    for (idx, seg) in prog.segments.iter().enumerate() {
        let ph_base = ELF64_EHDR_SIZE + idx * ELF64_PHDR_SIZE;
        let file_off = seg_file_offsets[idx];
        let filesz = seg.data.len() as u64;
        let memsz = seg.memsz.max(filesz);
        let diff = file_off ^ seg.vaddr;
        let p_align = if diff == 0 {
            0x1000u64
        } else {
            1u64 << diff.trailing_zeros().min(12)
        };

        let mut phdr = [0u8; ELF64_PHDR_SIZE];
        phdr[0..4].copy_from_slice(&PT_LOAD.to_le_bytes());
        phdr[4..8].copy_from_slice(&seg.flags.to_le_bytes());
        phdr[8..16].copy_from_slice(&file_off.to_le_bytes());
        phdr[16..24].copy_from_slice(&seg.vaddr.to_le_bytes());
        phdr[24..32].copy_from_slice(&seg.paddr.to_le_bytes());
        phdr[32..40].copy_from_slice(&filesz.to_le_bytes());
        phdr[40..48].copy_from_slice(&memsz.to_le_bytes());
        phdr[48..56].copy_from_slice(&p_align.to_le_bytes());
        body[ph_base..ph_base + ELF64_PHDR_SIZE].copy_from_slice(&phdr);
    }

    body
}

#[inline]
fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let slice = bytes.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

#[inline]
fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let slice = bytes.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline]
fn read_u64_le(bytes: &[u8], off: usize) -> Option<u64> {
    let slice = bytes.get(off..off.checked_add(8)?)?;
    Some(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn read_cstr(strtab: &[u8], offset: usize) -> Option<String> {
    let tail = strtab.get(offset..)?;
    let nul_pos = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
    Some(String::from_utf8_lossy(&tail[..nul_pos]).into_owned())
}

/// 解析任意 RV64 小端序 `ET_EXEC` / `ET_DYN` ELF64 镜像文件。
///
/// 支持 `simcore-asm` 生成的 ELF64 镜像以及外部 GNU GCC、Clang/LLD 或 Rust 工具链编译生成的
/// 标准 RISC-V 64 位内核与用户态 ELF 可执行文件。
///
/// # Examples
/// ```
/// use simcore_asm::{assemble, parse_elf64};
///
/// let prog = assemble(".text\n_start:\n    nop\n    ret\n").unwrap();
/// let loaded = parse_elf64(&prog.elf_bytes).unwrap();
/// assert_eq!(loaded.symbol_addr("_start"), Some(0x8000_0000));
/// ```
pub fn parse_elf64(bytes: &[u8]) -> Result<LoadedElf, ElfError> {
    if bytes.len() < ELF64_EHDR_SIZE {
        return Err(ElfError::Truncated("ELF64 header"));
    }
    if bytes[0..4] != ELF_MAGIC {
        return Err(ElfError::InvalidMagic);
    }
    if bytes[4] != ELFCLASS64 {
        return Err(ElfError::UnsupportedClass(bytes[4]));
    }
    if bytes[5] != ELFDATA2LSB {
        return Err(ElfError::UnsupportedEndian(bytes[5]));
    }

    let e_type = read_u16_le(bytes, 16).ok_or(ElfError::Truncated("e_type"))?;
    if e_type != ET_EXEC && e_type != ET_DYN {
        return Err(ElfError::UnsupportedType(e_type));
    }
    let e_machine = read_u16_le(bytes, 18).ok_or(ElfError::Truncated("e_machine"))?;
    if e_machine != EM_RISCV {
        return Err(ElfError::UnsupportedMachine(e_machine));
    }

    let entry = read_u64_le(bytes, 24).ok_or(ElfError::Truncated("e_entry"))?;
    let e_phoff = read_u64_le(bytes, 32).ok_or(ElfError::Truncated("e_phoff"))?;
    let e_shoff = read_u64_le(bytes, 40).ok_or(ElfError::Truncated("e_shoff"))?;
    let e_phentsize = read_u16_le(bytes, 54).ok_or(ElfError::Truncated("e_phentsize"))? as usize;
    let e_phnum = read_u16_le(bytes, 56).ok_or(ElfError::Truncated("e_phnum"))? as usize;
    let e_shentsize = read_u16_le(bytes, 58).ok_or(ElfError::Truncated("e_shentsize"))? as usize;
    let e_shnum = read_u16_le(bytes, 60).ok_or(ElfError::Truncated("e_shnum"))? as usize;

    // Parse PT_LOAD segments
    let mut segments = Vec::new();
    if e_phnum > 0 {
        if e_phentsize < ELF64_PHDR_SIZE {
            return Err(ElfError::CorruptSegment(format!(
                "e_phentsize ({e_phentsize}) smaller than 56"
            )));
        }
        let phoff = usize::try_from(e_phoff)
            .map_err(|_| ElfError::CorruptSegment("e_phoff overflows usize".to_string()))?;
        let ph_table_size = e_phnum
            .checked_mul(e_phentsize)
            .ok_or_else(|| ElfError::CorruptSegment("program header table size overflow".into()))?;
        if phoff
            .checked_add(ph_table_size)
            .map_or(true, |end| end > bytes.len())
        {
            return Err(ElfError::Truncated("program header table"));
        }

        for i in 0..e_phnum {
            let off = i
                .checked_mul(e_phentsize)
                .and_then(|d| phoff.checked_add(d))
                .ok_or_else(|| ElfError::CorruptSegment("program header offset overflow".into()))?;
            if off.checked_add(ELF64_PHDR_SIZE).map_or(true, |end| end > bytes.len()) {
                return Err(ElfError::Truncated("program header entry"));
            }

            let p_type = read_u32_le(bytes, off).ok_or(ElfError::Truncated("p_type"))?;
            if p_type != PT_LOAD {
                continue;
            }
            let p_flags = read_u32_le(bytes, off + 4).ok_or(ElfError::Truncated("p_flags"))?;
            let p_offset = read_u64_le(bytes, off + 8).ok_or(ElfError::Truncated("p_offset"))?;
            let p_vaddr = read_u64_le(bytes, off + 16).ok_or(ElfError::Truncated("p_vaddr"))?;
            let p_paddr = read_u64_le(bytes, off + 24).ok_or(ElfError::Truncated("p_paddr"))?;
            let p_filesz = read_u64_le(bytes, off + 32).ok_or(ElfError::Truncated("p_filesz"))?;
            let p_memsz = read_u64_le(bytes, off + 40).ok_or(ElfError::Truncated("p_memsz"))?;

            if p_filesz > p_memsz {
                return Err(ElfError::CorruptSegment(format!(
                    "PT_LOAD[{i}] p_filesz ({p_filesz:#x}) > p_memsz ({p_memsz:#x})"
                )));
            }
            if p_memsz == 0 && p_filesz == 0 {
                continue;
            }

            let data_off = usize::try_from(p_offset)
                .map_err(|_| ElfError::CorruptSegment("p_offset overflows usize".into()))?;
            let data_len = usize::try_from(p_filesz)
                .map_err(|_| ElfError::CorruptSegment("p_filesz overflows usize".into()))?;
            let data_end = data_off
                .checked_add(data_len)
                .ok_or_else(|| ElfError::CorruptSegment("segment data range overflow".into()))?;
            let seg_slice = bytes.get(data_off..data_end).ok_or_else(|| {
                ElfError::CorruptSegment(format!(
                    "PT_LOAD[{i}] data range {data_off:#x}..{data_end:#x} exceeds file size {:#x}",
                    bytes.len()
                ))
            })?;

            segments.push(LoadSegment {
                vaddr: p_vaddr,
                paddr: p_paddr,
                memsz: p_memsz,
                data: seg_slice.to_vec(),
                flags: p_flags,
            });
        }
    }

    // Parse .symtab / .dynsym symbols if section headers are present
    let mut symbols = Vec::new();
    if e_shoff != 0 && e_shnum > 0 {
        if e_shentsize < ELF64_SHDR_SIZE {
            return Err(ElfError::CorruptSection(format!(
                "e_shentsize ({e_shentsize}) smaller than 64"
            )));
        }
        let shoff = usize::try_from(e_shoff)
            .map_err(|_| ElfError::CorruptSection("e_shoff overflows usize".into()))?;
        let sh_table_size = e_shnum
            .checked_mul(e_shentsize)
            .ok_or_else(|| ElfError::CorruptSection("section header table size overflow".into()))?;
        if shoff
            .checked_add(sh_table_size)
            .map_or(true, |end| end > bytes.len())
        {
            return Err(ElfError::Truncated("section header table"));
        }

        #[derive(Clone, Copy)]
        struct RawShdr {
            sh_type: u32,
            sh_offset: usize,
            sh_size: usize,
            sh_link: usize,
            sh_entsize: usize,
        }

        let mut shdrs = Vec::with_capacity(e_shnum);
        for i in 0..e_shnum {
            let off = i
                .checked_mul(e_shentsize)
                .and_then(|d| shoff.checked_add(d))
                .ok_or_else(|| ElfError::CorruptSection("section header offset overflow".into()))?;
            if off.checked_add(ELF64_SHDR_SIZE).map_or(true, |end| end > bytes.len()) {
                return Err(ElfError::Truncated("section header entry"));
            }
            let sh_type = read_u32_le(bytes, off + 4).ok_or(ElfError::Truncated("sh_type"))?;
            let sh_offset = usize::try_from(
                read_u64_le(bytes, off + 24).ok_or(ElfError::Truncated("sh_offset"))?,
            )
            .map_err(|_| ElfError::CorruptSection("sh_offset overflows usize".into()))?;
            let sh_size = usize::try_from(
                read_u64_le(bytes, off + 32).ok_or(ElfError::Truncated("sh_size"))?,
            )
            .map_err(|_| ElfError::CorruptSection("sh_size overflows usize".into()))?;
            let sh_link =
                read_u32_le(bytes, off + 40).ok_or(ElfError::Truncated("sh_link"))? as usize;
            let sh_entsize = usize::try_from(
                read_u64_le(bytes, off + 56).ok_or(ElfError::Truncated("sh_entsize"))?,
            )
            .map_err(|_| ElfError::CorruptSection("sh_entsize overflows usize".into()))?;

            shdrs.push(RawShdr {
                sh_type,
                sh_offset,
                sh_size,
                sh_link,
                sh_entsize,
            });
        }

        for sh in &shdrs {
            if sh.sh_type != SHT_SYMTAB && sh.sh_type != SHT_DYNSYM {
                continue;
            }
            let Some(str_sh) = shdrs.get(sh.sh_link) else {
                return Err(ElfError::CorruptSection(format!(
                    "symbol table sh_link {} out of range (e_shnum = {})",
                    sh.sh_link, e_shnum
                )));
            };
            if str_sh.sh_type != SHT_STRTAB {
                continue;
            }
            let str_end = str_sh
                .sh_offset
                .checked_add(str_sh.sh_size)
                .ok_or_else(|| ElfError::CorruptSection("strtab bounds overflow".into()))?;
            let strtab_slice = bytes.get(str_sh.sh_offset..str_end).ok_or_else(|| {
                ElfError::CorruptSection("strtab range exceeds file size".into())
            })?;

            let sym_end = sh
                .sh_offset
                .checked_add(sh.sh_size)
                .ok_or_else(|| ElfError::CorruptSection("symtab bounds overflow".into()))?;
            let sym_slice = bytes.get(sh.sh_offset..sym_end).ok_or_else(|| {
                ElfError::CorruptSection("symtab range exceeds file size".into())
            })?;

            let entsize = sh.sh_entsize.max(ELF64_SYM_SIZE);
            let count = sym_slice.len() / entsize;
            // Skip entry 0 (STN_UNDEF)
            for idx in 1..count {
                let soff = idx * entsize;
                if soff + ELF64_SYM_SIZE > sym_slice.len() {
                    break;
                }
                let st_name = read_u32_le(sym_slice, soff).unwrap_or(0) as usize;
                let st_info = sym_slice[soff + 4];
                let st_type = st_info & 0x0F;
                if st_type == STT_SECTION || st_type == STT_FILE {
                    continue;
                }
                let st_shndx = read_u16_le(sym_slice, soff + 6).unwrap_or(0);
                if st_shndx == 0 {
                    // Undefined external symbol
                    continue;
                }
                let st_value = read_u64_le(sym_slice, soff + 8).unwrap_or(0);
                let st_size = read_u64_le(sym_slice, soff + 16).unwrap_or(0);

                let Some(name) = read_cstr(strtab_slice, st_name) else {
                    continue;
                };
                if name.is_empty() || name.starts_with("$x") || name.starts_with("$d") {
                    continue;
                }
                symbols.push(AsmSymbol {
                    name,
                    addr: st_value,
                    size: st_size,
                });
            }
        }
    }

    Ok(LoadedElf {
        entry,
        segments,
        symbols,
    })
}
