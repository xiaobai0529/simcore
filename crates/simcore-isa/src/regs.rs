//! 通用寄存器（GPR）ABI 命名与解析模块 / General-Purpose Register Metadata
//!
//! 提供 RISC-V 32 个 64 位整数通用寄存器（`x0`..`x31`）与标准 RISC-V 调用约定（Calling Convention）
//! ABI 别名（`zero`, `ra`, `sp`, `gp`, `tp`, `t0`..`t6`, `s0`/`fp`..`s11`, `a0`..`a7`）之间的双向映射。

/// RISC-V 32 个通用寄存器的标准 ABI 名称表。
pub const REG_ABI_NAMES: [&str; 32] = [
    "zero", "ra", "sp", "gp", "tp", "t0", "t1", "t2", "s0", "s1", "a0", "a1", "a2", "a3", "a4",
    "a5", "a6", "a7", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9", "s10", "s11", "t3", "t4",
    "t5", "t6",
];

/// 获取通用寄存器编号（`0..=31`）对应的标准 RISC-V ABI 名称。
///
/// 若 `idx >= 32`，返回 `"invalid"` 而不会触发 panic。
///
/// # Examples
/// ```
/// use simcore_isa::reg_abi_name;
/// assert_eq!(reg_abi_name(0), "zero");
/// assert_eq!(reg_abi_name(2), "sp");
/// assert_eq!(reg_abi_name(8), "s0");
/// assert_eq!(reg_abi_name(10), "a0");
/// assert_eq!(reg_abi_name(31), "t6");
/// ```
#[inline]
pub const fn reg_abi_name(idx: u8) -> &'static str {
    if (idx as usize) < REG_ABI_NAMES.len() {
        REG_ABI_NAMES[idx as usize]
    } else {
        "invalid"
    }
}

/// 将寄存器文本名称解析为寄存器索引（`0..=31`）。
///
/// 同时支持架构寄存器名（`x0`..`x31`）和标准 ABI 名称（`zero`, `ra`, `sp`, `gp`, `tp`,
/// `fp`/`s0`, `s1`..`s11`, `a0`..`a7`, `t0`..`t6`），大小写不敏感。
///
/// # Examples
/// ```
/// use simcore_isa::parse_reg;
/// assert_eq!(parse_reg("zero"), Some(0));
/// assert_eq!(parse_reg("x0"), Some(0));
/// assert_eq!(parse_reg("fp"), Some(8));
/// assert_eq!(parse_reg("s0"), Some(8));
/// assert_eq!(parse_reg("a7"), Some(17));
/// assert_eq!(parse_reg("x31"), Some(31));
/// assert_eq!(parse_reg("x32"), None);
/// ```
pub fn parse_reg(name: &str) -> Option<u8> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 4 || !trimmed.is_ascii() {
        return None;
    }

    let mut buf = [0u8; 4];
    let bytes = trimmed.as_bytes();
    buf[..bytes.len()].copy_from_slice(bytes);
    buf[..bytes.len()].make_ascii_lowercase();

    match &buf[..bytes.len()] {
        b"x0" | b"zero" => Some(0),
        b"x1" | b"ra" => Some(1),
        b"x2" | b"sp" => Some(2),
        b"x3" | b"gp" => Some(3),
        b"x4" | b"tp" => Some(4),
        b"x5" | b"t0" => Some(5),
        b"x6" | b"t1" => Some(6),
        b"x7" | b"t2" => Some(7),
        b"x8" | b"s0" | b"fp" => Some(8),
        b"x9" | b"s1" => Some(9),
        b"x10" | b"a0" => Some(10),
        b"x11" | b"a1" => Some(11),
        b"x12" | b"a2" => Some(12),
        b"x13" | b"a3" => Some(13),
        b"x14" | b"a4" => Some(14),
        b"x15" | b"a5" => Some(15),
        b"x16" | b"a6" => Some(16),
        b"x17" | b"a7" => Some(17),
        b"x18" | b"s2" => Some(18),
        b"x19" | b"s3" => Some(19),
        b"x20" | b"s4" => Some(20),
        b"x21" | b"s5" => Some(21),
        b"x22" | b"s6" => Some(22),
        b"x23" | b"s7" => Some(23),
        b"x24" | b"s8" => Some(24),
        b"x25" | b"s9" => Some(25),
        b"x26" | b"s10" => Some(26),
        b"x27" | b"s11" => Some(27),
        b"x28" | b"t3" => Some(28),
        b"x29" | b"t4" => Some(29),
        b"x30" | b"t5" => Some(30),
        b"x31" | b"t6" => Some(31),
        _ => None,
    }
}
