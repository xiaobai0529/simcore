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
    if trimmed.is_empty() || trimmed.len() > 4 {
        return None;
    }

    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "x0" | "zero" => Some(0),
        "x1" | "ra" => Some(1),
        "x2" | "sp" => Some(2),
        "x3" | "gp" => Some(3),
        "x4" | "tp" => Some(4),
        "x5" | "t0" => Some(5),
        "x6" | "t1" => Some(6),
        "x7" | "t2" => Some(7),
        "x8" | "s0" | "fp" => Some(8),
        "x9" | "s1" => Some(9),
        "x10" | "a0" => Some(10),
        "x11" | "a1" => Some(11),
        "x12" | "a2" => Some(12),
        "x13" | "a3" => Some(13),
        "x14" | "a4" => Some(14),
        "x15" | "a5" => Some(15),
        "x16" | "a6" => Some(16),
        "x17" | "a7" => Some(17),
        "x18" | "s2" => Some(18),
        "x19" | "s3" => Some(19),
        "x20" | "s4" => Some(20),
        "x21" | "s5" => Some(21),
        "x22" | "s6" => Some(22),
        "x23" | "s7" => Some(23),
        "x24" | "s8" => Some(24),
        "x25" | "s9" => Some(25),
        "x26" | "s10" => Some(26),
        "x27" | "s11" => Some(27),
        "x28" | "t3" => Some(28),
        "x29" | "t4" => Some(29),
        "x30" | "t5" => Some(30),
        "x31" | "t6" => Some(31),
        _ => None,
    }
}
