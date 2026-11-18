//! 指令抽象语法树（Instruction AST）定义模块 / Canonical RV64IMAC Instruction AST
//!
//! 本模块定义了 SimCore 模拟引擎、内置汇编器与反汇编器共享的规范化指令表示：
//! - [`DecodedInstr`]：携带规范化 [`Instr`]、原始机器码位模式 `raw` 以及指令字节长度 `len`（RVC 为 `2`，标准指令为 `4`）。
//! - [`Instr`]：完整覆盖 RV64I、RV64M、RV64A、Zicsr、Zifencei 与特权级系统指令集；所有 16 位 RVC 压缩指令在解码阶段即被无损展开为规范化 [`Instr`]。
//!
//! ### 立即数与偏移量约定（Immediate & Offset Convention）
//! - 所有立即数 `imm` 与分支/跳转/访存偏移量 `offset` 在解码后均已完成 **64 位有符号扩展（Sign-Extended `i64`）**。
//! - [`Instr::Lui`] 与 [`Instr::Auipc`] 的 `imm` 存储 **已左移 12 位并按第 31 位符号扩展至 64 位** 的字节级立即数
//!   （即 `((raw & 0xffff_f000) as i32) as i64`，低 12 位恒为 `0`），执行引擎可直接写作 `regs[rd] = imm as u64` 或 `pc.wrapping_add(imm as u64)`，且与 RVC `C.LUI` 展开完全统一。
//! - [`Instr::Jal`] 与分支指令的 `offset` 存储已左移 1 位并符号扩展的字节偏移量（偶数值）。

/// 解码后的完整指令单元（Decoded Instruction Packet）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodedInstr {
    /// 规范化后的 RISC-V 指令操作（16 位 RVC 指令亦展开至此表示）
    pub op: Instr,
    /// 原始机器码字（对于 `len == 2` 的 RVC 指令，低 16 位存放压缩半字，高 16 位为 `0`）
    pub raw: u32,
    /// 指令字节长度：RVC 压缩指令为 `2`，标准 32 位指令为 `4`
    pub len: u8,
}

impl DecodedInstr {
    /// 判断该指令是否来自 16 位 RVC 压缩扩展。
    #[inline]
    pub const fn is_compressed(&self) -> bool {
        self.len == 2
    }
}

/// 规范化 RV64IMAC + Zicsr + Zifencei + Privileged 指令枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instr {
    // ========================================================================
    // RV64I Base Integer Instruction Set
    // ========================================================================
    /// Load Upper Immediate (`rd = imm`, where `imm` is pre-shifted `<< 12` and sign-extended from bit 31)
    Lui { rd: u8, imm: i64 },
    /// Add Upper Immediate to PC (`rd = pc + imm`, where `imm` is pre-shifted `<< 12` and sign-extended from bit 31)
    Auipc { rd: u8, imm: i64 },

    /// Jump and Link (`rd = pc + len; pc = pc + offset`)
    Jal { rd: u8, offset: i64 },
    /// Jump and Link Register (`t = pc + len; pc = (rs1 + offset) & !1; rd = t`)
    Jalr { rd: u8, rs1: u8, offset: i64 },

    /// Branch if Equal (`if rs1 == rs2 { pc += offset }`)
    Beq { rs1: u8, rs2: u8, offset: i64 },
    /// Branch if Not Equal (`if rs1 != rs2 { pc += offset }`)
    Bne { rs1: u8, rs2: u8, offset: i64 },
    /// Branch if Less Than, Signed (`if (rs1 as i64) < (rs2 as i64) { pc += offset }`)
    Blt { rs1: u8, rs2: u8, offset: i64 },
    /// Branch if Greater or Equal, Signed (`if (rs1 as i64) >= (rs2 as i64) { pc += offset }`)
    Bge { rs1: u8, rs2: u8, offset: i64 },
    /// Branch if Less Than, Unsigned (`if rs1 < rs2 { pc += offset }`)
    Bltu { rs1: u8, rs2: u8, offset: i64 },
    /// Branch if Greater or Equal, Unsigned (`if rs1 >= rs2 { pc += offset }`)
    Bgeu { rs1: u8, rs2: u8, offset: i64 },

    /// Load Byte, Sign-Extended (`i8 -> i64`)
    Lb { rd: u8, rs1: u8, offset: i64 },
    /// Load Halfword, Sign-Extended (`i16 -> i64`)
    Lh { rd: u8, rs1: u8, offset: i64 },
    /// Load Word, Sign-Extended (`i32 -> i64`)
    Lw { rd: u8, rs1: u8, offset: i64 },
    /// Load Doubleword (`u64`)
    Ld { rd: u8, rs1: u8, offset: i64 },
    /// Load Byte, Zero-Extended (`u8 -> u64`)
    Lbu { rd: u8, rs1: u8, offset: i64 },
    /// Load Halfword, Zero-Extended (`u16 -> u64`)
    Lhu { rd: u8, rs1: u8, offset: i64 },
    /// Load Word, Zero-Extended (`u32 -> u64`)
    Lwu { rd: u8, rs1: u8, offset: i64 },

    /// Store Byte (`mem[rs1 + offset] = rs2[7:0]`)
    Sb { rs1: u8, rs2: u8, offset: i64 },
    /// Store Halfword (`mem[rs1 + offset] = rs2[15:0]`)
    Sh { rs1: u8, rs2: u8, offset: i64 },
    /// Store Word (`mem[rs1 + offset] = rs2[31:0]`)
    Sw { rs1: u8, rs2: u8, offset: i64 },
    /// Store Doubleword (`mem[rs1 + offset] = rs2[63:0]`)
    Sd { rs1: u8, rs2: u8, offset: i64 },

    /// Add Immediate (`rd = rs1 + imm`)
    Addi { rd: u8, rs1: u8, imm: i64 },
    /// Set Less Than Immediate, Signed
    Slti { rd: u8, rs1: u8, imm: i64 },
    /// Set Less Than Immediate, Unsigned
    Sltiu { rd: u8, rs1: u8, imm: i64 },
    /// Bitwise XOR Immediate
    Xori { rd: u8, rs1: u8, imm: i64 },
    /// Bitwise OR Immediate
    Ori { rd: u8, rs1: u8, imm: i64 },
    /// Bitwise AND Immediate
    Andi { rd: u8, rs1: u8, imm: i64 },
    /// Shift Left Logical Immediate (`shamt` in `0..64`)
    Slli { rd: u8, rs1: u8, shamt: u8 },
    /// Shift Right Logical Immediate (`shamt` in `0..64`)
    Srli { rd: u8, rs1: u8, shamt: u8 },
    /// Shift Right Arithmetic Immediate (`shamt` in `0..64`)
    Srai { rd: u8, rs1: u8, shamt: u8 },

    /// Add Immediate Word, Sign-Extended 32-bit Result (`RV64I`)
    Addiw { rd: u8, rs1: u8, imm: i64 },
    /// Shift Left Logical Immediate Word (`shamt` in `0..32`, `RV64I`)
    Slliw { rd: u8, rs1: u8, shamt: u8 },
    /// Shift Right Logical Immediate Word (`shamt` in `0..32`, `RV64I`)
    Srliw { rd: u8, rs1: u8, shamt: u8 },
    /// Shift Right Arithmetic Immediate Word (`shamt` in `0..32`, `RV64I`)
    Sraiw { rd: u8, rs1: u8, shamt: u8 },

    /// 64-bit Add
    Add { rd: u8, rs1: u8, rs2: u8 },
    /// 64-bit Subtract
    Sub { rd: u8, rs1: u8, rs2: u8 },
    /// 64-bit Shift Left Logical
    Sll { rd: u8, rs1: u8, rs2: u8 },
    /// Set Less Than, Signed
    Slt { rd: u8, rs1: u8, rs2: u8 },
    /// Set Less Than, Unsigned
    Sltu { rd: u8, rs1: u8, rs2: u8 },
    /// Bitwise XOR
    Xor { rd: u8, rs1: u8, rs2: u8 },
    /// 64-bit Shift Right Logical
    Srl { rd: u8, rs1: u8, rs2: u8 },
    /// 64-bit Shift Right Arithmetic
    Sra { rd: u8, rs1: u8, rs2: u8 },
    /// Bitwise OR
    Or { rd: u8, rs1: u8, rs2: u8 },
    /// Bitwise AND
    And { rd: u8, rs1: u8, rs2: u8 },

    /// 32-bit Add Word, Sign-Extended (`RV64I`)
    Addw { rd: u8, rs1: u8, rs2: u8 },
    /// 32-bit Subtract Word, Sign-Extended (`RV64I`)
    Subw { rd: u8, rs1: u8, rs2: u8 },
    /// 32-bit Shift Left Logical Word, Sign-Extended (`RV64I`)
    Sllw { rd: u8, rs1: u8, rs2: u8 },
    /// 32-bit Shift Right Logical Word, Sign-Extended (`RV64I`)
    Srlw { rd: u8, rs1: u8, rs2: u8 },
    /// 32-bit Shift Right Arithmetic Word, Sign-Extended (`RV64I`)
    Sraw { rd: u8, rs1: u8, rs2: u8 },

    /// Memory Ordering Fence (`fence`)
    Fence,
    /// Instruction-Stream Synchronization (`fence.i`, Zifencei)
    FenceI,
    /// Environment Call (`ecall`)
    Ecall,
    /// Environment Breakpoint (`ebreak`)
    Ebreak,

    // ========================================================================
    // RV64M Standard Extension for Integer Multiplication and Division
    // ========================================================================
    /// Multiply (low 64 bits)
    Mul { rd: u8, rs1: u8, rs2: u8 },
    /// Multiply High Signed × Signed (upper 64 bits of 128-bit product)
    Mulh { rd: u8, rs1: u8, rs2: u8 },
    /// Multiply High Signed × Unsigned (upper 64 bits of 128-bit product)
    Mulhsu { rd: u8, rs1: u8, rs2: u8 },
    /// Multiply High Unsigned × Unsigned (upper 64 bits of 128-bit product)
    Mulhu { rd: u8, rs1: u8, rs2: u8 },
    /// Divide, Signed 64-bit
    Div { rd: u8, rs1: u8, rs2: u8 },
    /// Divide, Unsigned 64-bit
    Divu { rd: u8, rs1: u8, rs2: u8 },
    /// Remainder, Signed 64-bit
    Rem { rd: u8, rs1: u8, rs2: u8 },
    /// Remainder, Unsigned 64-bit
    Remu { rd: u8, rs1: u8, rs2: u8 },
    /// Multiply Word, Sign-Extended 32-bit (`RV64M`)
    Mulw { rd: u8, rs1: u8, rs2: u8 },
    /// Divide Word, Signed 32-bit (`RV64M`)
    Divw { rd: u8, rs1: u8, rs2: u8 },
    /// Divide Word, Unsigned 32-bit (`RV64M`)
    Divuw { rd: u8, rs1: u8, rs2: u8 },
    /// Remainder Word, Signed 32-bit (`RV64M`)
    Remw { rd: u8, rs1: u8, rs2: u8 },
    /// Remainder Word, Unsigned 32-bit (`RV64M`)
    Remuw { rd: u8, rs1: u8, rs2: u8 },

    // ========================================================================
    // RV64A Standard Extension for Atomic Instructions
    // ========================================================================
    /// Load-Reserved Word (`lr.w`)
    LrW { rd: u8, rs1: u8, aq: bool, rl: bool },
    /// Store-Conditional Word (`sc.w`)
    ScW {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic Swap Word (`amoswap.w`)
    AmoswapW {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic Add Word (`amoadd.w`)
    AmoaddW {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic XOR Word (`amoxor.w`)
    AmoxorW {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic AND Word (`amoand.w`)
    AmoandW {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic OR Word (`amoor.w`)
    AmoorW {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic Minimum Word, Signed (`amomin.w`)
    AmominW {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic Maximum Word, Signed (`amomax.w`)
    AmomaxW {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic Minimum Word, Unsigned (`amominu.w`)
    AmominuW {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic Maximum Word, Unsigned (`amomaxu.w`)
    AmomaxuW {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },

    /// Load-Reserved Doubleword (`lr.d`, `RV64A`)
    LrD { rd: u8, rs1: u8, aq: bool, rl: bool },
    /// Store-Conditional Doubleword (`sc.d`, `RV64A`)
    ScD {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic Swap Doubleword (`amoswap.d`, `RV64A`)
    AmoswapD {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic Add Doubleword (`amoadd.d`, `RV64A`)
    AmoaddD {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic XOR Doubleword (`amoxor.d`, `RV64A`)
    AmoxorD {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic AND Doubleword (`amoand.d`, `RV64A`)
    AmoandD {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic OR Doubleword (`amoor.d`, `RV64A`)
    AmoorD {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic Minimum Doubleword, Signed (`amomin.d`, `RV64A`)
    AmominD {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic Maximum Doubleword, Signed (`amomax.d`, `RV64A`)
    AmomaxD {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic Minimum Doubleword, Unsigned (`amominu.d`, `RV64A`)
    AmominuD {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },
    /// Atomic Maximum Doubleword, Unsigned (`amomaxu.d`, `RV64A`)
    AmomaxuD {
        rd: u8,
        rs1: u8,
        rs2: u8,
        aq: bool,
        rl: bool,
    },

    // ========================================================================
    // Zicsr & Privileged System Instructions
    // ========================================================================
    /// Atomic Read/Write CSR (`csrrw`)
    Csrrw { rd: u8, rs1: u8, csr: u16 },
    /// Atomic Read and Set Bits in CSR (`csrrs`)
    Csrrs { rd: u8, rs1: u8, csr: u16 },
    /// Atomic Read and Clear Bits in CSR (`csrrc`)
    Csrrc { rd: u8, rs1: u8, csr: u16 },
    /// Atomic Read/Write CSR Immediate (`csrrwi`, 5-bit `zimm`)
    Csrrwi { rd: u8, zimm: u8, csr: u16 },
    /// Atomic Read and Set Bits in CSR Immediate (`csrrsi`, 5-bit `zimm`)
    Csrrsi { rd: u8, zimm: u8, csr: u16 },
    /// Atomic Read and Clear Bits in CSR Immediate (`csrrci`, 5-bit `zimm`)
    Csrrci { rd: u8, zimm: u8, csr: u16 },

    /// Machine-Mode Trap Return (`mret`)
    Mret,
    /// Supervisor-Mode Trap Return (`sret`)
    Sret,
    /// Wait for Interrupt (`wfi`)
    Wfi,
    /// Supervisor Memory-Management Fence (`sfence.vma`)
    SfenceVma { rs1: u8, rs2: u8 },

    // ========================================================================
    // RVA22/RVA23 Zba — Address Generation Extension (8 instructions)
    // ========================================================================
    /// Add Unsigned Word (`add.uw`: `rd = zext32(rs1) + rs2`)
    AddUw { rd: u8, rs1: u8, rs2: u8 },
    /// Shift Left by 1 and Add (`sh1add`: `rd = (rs1 << 1) + rs2`)
    Sh1add { rd: u8, rs1: u8, rs2: u8 },
    /// Shift Unsigned Word Left by 1 and Add (`sh1add.uw`: `rd = (zext32(rs1) << 1) + rs2`)
    Sh1addUw { rd: u8, rs1: u8, rs2: u8 },
    /// Shift Left by 2 and Add (`sh2add`: `rd = (rs1 << 2) + rs2`)
    Sh2add { rd: u8, rs1: u8, rs2: u8 },
    /// Shift Unsigned Word Left by 2 and Add (`sh2add.uw`: `rd = (zext32(rs1) << 2) + rs2`)
    Sh2addUw { rd: u8, rs1: u8, rs2: u8 },
    /// Shift Left by 3 and Add (`sh3add`: `rd = (rs1 << 3) + rs2`)
    Sh3add { rd: u8, rs1: u8, rs2: u8 },
    /// Shift Unsigned Word Left by 3 and Add (`sh3add.uw`: `rd = (zext32(rs1) << 3) + rs2`)
    Sh3addUw { rd: u8, rs1: u8, rs2: u8 },
    /// Shift Left Logical Immediate Unsigned Word (`slli.uw`: `rd = zext32(rs1) << shamt`, `shamt` in `0..64`)
    SlliUw { rd: u8, rs1: u8, shamt: u8 },

    // ========================================================================
    // RVA22/RVA23 Zbb — Basic Bit-Manipulation Extension (24 instructions)
    // ========================================================================
    /// Bitwise AND with Inverted Operand (`andn`: `rd = rs1 & !rs2`)
    Andn { rd: u8, rs1: u8, rs2: u8 },
    /// Bitwise OR with Inverted Operand (`orn`: `rd = rs1 | !rs2`)
    Orn { rd: u8, rs1: u8, rs2: u8 },
    /// Bitwise XNOR (`xnor`: `rd = !(rs1 ^ rs2)`)
    Xnor { rd: u8, rs1: u8, rs2: u8 },
    /// Signed Maximum (`max`)
    Max { rd: u8, rs1: u8, rs2: u8 },
    /// Unsigned Maximum (`maxu`)
    Maxu { rd: u8, rs1: u8, rs2: u8 },
    /// Signed Minimum (`min`)
    Min { rd: u8, rs1: u8, rs2: u8 },
    /// Unsigned Minimum (`minu`)
    Minu { rd: u8, rs1: u8, rs2: u8 },
    /// Rotate Left 64-bit (`rol`)
    Rol { rd: u8, rs1: u8, rs2: u8 },
    /// Rotate Left 32-bit Word, Sign-Extended (`rolw`)
    Rolw { rd: u8, rs1: u8, rs2: u8 },
    /// Rotate Right 64-bit (`ror`)
    Ror { rd: u8, rs1: u8, rs2: u8 },
    /// Rotate Right 32-bit Word, Sign-Extended (`rorw`)
    Rorw { rd: u8, rs1: u8, rs2: u8 },
    /// Rotate Right Immediate 64-bit (`rori`, `shamt` in `0..64`)
    Rori { rd: u8, rs1: u8, shamt: u8 },
    /// Rotate Right Immediate 32-bit Word (`roriw`, `shamt` in `0..32`)
    Roriw { rd: u8, rs1: u8, shamt: u8 },
    /// Count Leading Zeros 64-bit (`clz`)
    Clz { rd: u8, rs1: u8 },
    /// Count Leading Zeros 32-bit Word (`clzw`)
    Clzw { rd: u8, rs1: u8 },
    /// Count Trailing Zeros 64-bit (`ctz`)
    Ctz { rd: u8, rs1: u8 },
    /// Count Trailing Zeros 32-bit Word (`ctzw`)
    Ctzw { rd: u8, rs1: u8 },
    /// Count Population (Set Bits) 64-bit (`cpop`)
    Cpop { rd: u8, rs1: u8 },
    /// Count Population (Set Bits) 32-bit Word (`cpopw`)
    Cpopw { rd: u8, rs1: u8 },
    /// Sign-Extend Byte (`sext.b`)
    SextB { rd: u8, rs1: u8 },
    /// Sign-Extend Halfword (`sext.h`)
    SextH { rd: u8, rs1: u8 },
    /// Zero-Extend Halfword (`zext.h`, RV64 `0x0800403b`)
    ZextH { rd: u8, rs1: u8 },
    /// Bitwise OR-Combine, Byte Granule (`orc.b`, `0x28705013`)
    OrcB { rd: u8, rs1: u8 },
    /// Byte-Reverse 64-bit (`rev8`, RV64 `0x6b805013`)
    Rev8 { rd: u8, rs1: u8 },

    // ========================================================================
    // RVA23 Zicond v1.0 — Integer Conditional Operations (2 instructions)
    // ========================================================================
    /// Conditional Zero if Equal to Zero (`czero.eqz`: `rd = (rs2 == 0) ? 0 : rs1`)
    CzeroEqz { rd: u8, rs1: u8, rs2: u8 },
    /// Conditional Zero if Non-Zero (`czero.nez`: `rd = (rs2 != 0) ? 0 : rs1`)
    CzeroNez { rd: u8, rs1: u8, rs2: u8 },

    // ========================================================================
    // RVA22/RVA23 Zbs — Single-Bit Manipulation Extension (8 instructions)
    // ========================================================================
    /// Single-Bit Clear, Register (`bclr`: `rd = rs1 & !(1 << (rs2 & 63))`)
    Bclr { rd: u8, rs1: u8, rs2: u8 },
    /// Single-Bit Extract, Register (`bext`: `rd = (rs1 >> (rs2 & 63)) & 1`)
    Bext { rd: u8, rs1: u8, rs2: u8 },
    /// Single-Bit Invert, Register (`binv`: `rd = rs1 ^ (1 << (rs2 & 63))`)
    Binv { rd: u8, rs1: u8, rs2: u8 },
    /// Single-Bit Set, Register (`bset`: `rd = rs1 | (1 << (rs2 & 63))`)
    Bset { rd: u8, rs1: u8, rs2: u8 },
    /// Single-Bit Clear, Immediate (`bclri`, `shamt` in `0..64`)
    Bclri { rd: u8, rs1: u8, shamt: u8 },
    /// Single-Bit Extract, Immediate (`bexti`, `shamt` in `0..64`)
    Bexti { rd: u8, rs1: u8, shamt: u8 },
    /// Single-Bit Invert, Immediate (`binvi`, `shamt` in `0..64`)
    Binvi { rd: u8, rs1: u8, shamt: u8 },
    /// Single-Bit Set, Immediate (`bseti`, `shamt` in `0..64`)
    Bseti { rd: u8, rs1: u8, shamt: u8 },
}

impl Instr {
    /// 判断该指令是否为基本块终结指令（分支、跳转、环境调用、特权返回、页表/指令缓存刷新等），
    /// 供 `simcore-core` 的 Basic-Block Decode Cache 进行块边界切分。
    #[inline]
    pub const fn is_terminator(&self) -> bool {
        matches!(
            self,
            Self::Jal { .. }
                | Self::Jalr { .. }
                | Self::Beq { .. }
                | Self::Bne { .. }
                | Self::Blt { .. }
                | Self::Bge { .. }
                | Self::Bltu { .. }
                | Self::Bgeu { .. }
                | Self::FenceI
                | Self::Ecall
                | Self::Ebreak
                | Self::Mret
                | Self::Sret
                | Self::Wfi
                | Self::SfenceVma { .. }
                | Self::Csrrw { .. }
                | Self::Csrrs { .. }
                | Self::Csrrc { .. }
                | Self::Csrrwi { .. }
                | Self::Csrrsi { .. }
                | Self::Csrrci { .. }
        )
    }

    /// 提取指令的目的寄存器字段 `rd`（若指令格式包含 `rd` 则返回 `Some(rd)`，否则返回 `None`）。
    ///
    /// 可直接用于 `simcore-pipeline` 流水线数据冒险（RAW Hazard）检测与寄存器写回追踪。
    #[inline]
    pub const fn rd(&self) -> Option<u8> {
        match *self {
            Self::Lui { rd, .. }
            | Self::Auipc { rd, .. }
            | Self::Jal { rd, .. }
            | Self::Jalr { rd, .. }
            | Self::Lb { rd, .. }
            | Self::Lh { rd, .. }
            | Self::Lw { rd, .. }
            | Self::Ld { rd, .. }
            | Self::Lbu { rd, .. }
            | Self::Lhu { rd, .. }
            | Self::Lwu { rd, .. }
            | Self::Addi { rd, .. }
            | Self::Slti { rd, .. }
            | Self::Sltiu { rd, .. }
            | Self::Xori { rd, .. }
            | Self::Ori { rd, .. }
            | Self::Andi { rd, .. }
            | Self::Slli { rd, .. }
            | Self::Srli { rd, .. }
            | Self::Srai { rd, .. }
            | Self::Addiw { rd, .. }
            | Self::Slliw { rd, .. }
            | Self::Srliw { rd, .. }
            | Self::Sraiw { rd, .. }
            | Self::Add { rd, .. }
            | Self::Sub { rd, .. }
            | Self::Sll { rd, .. }
            | Self::Slt { rd, .. }
            | Self::Sltu { rd, .. }
            | Self::Xor { rd, .. }
            | Self::Srl { rd, .. }
            | Self::Sra { rd, .. }
            | Self::Or { rd, .. }
            | Self::And { rd, .. }
            | Self::Addw { rd, .. }
            | Self::Subw { rd, .. }
            | Self::Sllw { rd, .. }
            | Self::Srlw { rd, .. }
            | Self::Sraw { rd, .. }
            | Self::Mul { rd, .. }
            | Self::Mulh { rd, .. }
            | Self::Mulhsu { rd, .. }
            | Self::Mulhu { rd, .. }
            | Self::Div { rd, .. }
            | Self::Divu { rd, .. }
            | Self::Rem { rd, .. }
            | Self::Remu { rd, .. }
            | Self::Mulw { rd, .. }
            | Self::Divw { rd, .. }
            | Self::Divuw { rd, .. }
            | Self::Remw { rd, .. }
            | Self::Remuw { rd, .. }
            | Self::LrW { rd, .. }
            | Self::ScW { rd, .. }
            | Self::AmoswapW { rd, .. }
            | Self::AmoaddW { rd, .. }
            | Self::AmoxorW { rd, .. }
            | Self::AmoandW { rd, .. }
            | Self::AmoorW { rd, .. }
            | Self::AmominW { rd, .. }
            | Self::AmomaxW { rd, .. }
            | Self::AmominuW { rd, .. }
            | Self::AmomaxuW { rd, .. }
            | Self::LrD { rd, .. }
            | Self::ScD { rd, .. }
            | Self::AmoswapD { rd, .. }
            | Self::AmoaddD { rd, .. }
            | Self::AmoxorD { rd, .. }
            | Self::AmoandD { rd, .. }
            | Self::AmoorD { rd, .. }
            | Self::AmominD { rd, .. }
            | Self::AmomaxD { rd, .. }
            | Self::AmominuD { rd, .. }
            | Self::AmomaxuD { rd, .. }
            | Self::Csrrw { rd, .. }
            | Self::Csrrs { rd, .. }
            | Self::Csrrc { rd, .. }
            | Self::Csrrwi { rd, .. }
            | Self::Csrrsi { rd, .. }
            | Self::Csrrci { rd, .. }
            | Self::AddUw { rd, .. }
            | Self::Sh1add { rd, .. }
            | Self::Sh1addUw { rd, .. }
            | Self::Sh2add { rd, .. }
            | Self::Sh2addUw { rd, .. }
            | Self::Sh3add { rd, .. }
            | Self::Sh3addUw { rd, .. }
            | Self::SlliUw { rd, .. }
            | Self::Andn { rd, .. }
            | Self::Orn { rd, .. }
            | Self::Xnor { rd, .. }
            | Self::Max { rd, .. }
            | Self::Maxu { rd, .. }
            | Self::Min { rd, .. }
            | Self::Minu { rd, .. }
            | Self::Rol { rd, .. }
            | Self::Rolw { rd, .. }
            | Self::Ror { rd, .. }
            | Self::Rorw { rd, .. }
            | Self::Rori { rd, .. }
            | Self::Roriw { rd, .. }
            | Self::Clz { rd, .. }
            | Self::Clzw { rd, .. }
            | Self::Ctz { rd, .. }
            | Self::Ctzw { rd, .. }
            | Self::Cpop { rd, .. }
            | Self::Cpopw { rd, .. }
            | Self::SextB { rd, .. }
            | Self::SextH { rd, .. }
            | Self::ZextH { rd, .. }
            | Self::OrcB { rd, .. }
            | Self::Rev8 { rd, .. }
            | Self::CzeroEqz { rd, .. }
            | Self::CzeroNez { rd, .. }
            | Self::Bclr { rd, .. }
            | Self::Bext { rd, .. }
            | Self::Binv { rd, .. }
            | Self::Bset { rd, .. }
            | Self::Bclri { rd, .. }
            | Self::Bexti { rd, .. }
            | Self::Binvi { rd, .. }
            | Self::Bseti { rd, .. } => Some(rd),

            Self::Beq { .. }
            | Self::Bne { .. }
            | Self::Blt { .. }
            | Self::Bge { .. }
            | Self::Bltu { .. }
            | Self::Bgeu { .. }
            | Self::Sb { .. }
            | Self::Sh { .. }
            | Self::Sw { .. }
            | Self::Sd { .. }
            | Self::Fence
            | Self::FenceI
            | Self::Ecall
            | Self::Ebreak
            | Self::Mret
            | Self::Sret
            | Self::Wfi
            | Self::SfenceVma { .. } => None,
        }
    }

    /// 提取指令的第一源寄存器字段 `rs1`（若存在则返回 `Some(rs1)`，否则返回 `None`）。
    #[inline]
    pub const fn rs1(&self) -> Option<u8> {
        match *self {
            Self::Jalr { rs1, .. }
            | Self::Beq { rs1, .. }
            | Self::Bne { rs1, .. }
            | Self::Blt { rs1, .. }
            | Self::Bge { rs1, .. }
            | Self::Bltu { rs1, .. }
            | Self::Bgeu { rs1, .. }
            | Self::Lb { rs1, .. }
            | Self::Lh { rs1, .. }
            | Self::Lw { rs1, .. }
            | Self::Ld { rs1, .. }
            | Self::Lbu { rs1, .. }
            | Self::Lhu { rs1, .. }
            | Self::Lwu { rs1, .. }
            | Self::Sb { rs1, .. }
            | Self::Sh { rs1, .. }
            | Self::Sw { rs1, .. }
            | Self::Sd { rs1, .. }
            | Self::Addi { rs1, .. }
            | Self::Slti { rs1, .. }
            | Self::Sltiu { rs1, .. }
            | Self::Xori { rs1, .. }
            | Self::Ori { rs1, .. }
            | Self::Andi { rs1, .. }
            | Self::Slli { rs1, .. }
            | Self::Srli { rs1, .. }
            | Self::Srai { rs1, .. }
            | Self::Addiw { rs1, .. }
            | Self::Slliw { rs1, .. }
            | Self::Srliw { rs1, .. }
            | Self::Sraiw { rs1, .. }
            | Self::Add { rs1, .. }
            | Self::Sub { rs1, .. }
            | Self::Sll { rs1, .. }
            | Self::Slt { rs1, .. }
            | Self::Sltu { rs1, .. }
            | Self::Xor { rs1, .. }
            | Self::Srl { rs1, .. }
            | Self::Sra { rs1, .. }
            | Self::Or { rs1, .. }
            | Self::And { rs1, .. }
            | Self::Addw { rs1, .. }
            | Self::Subw { rs1, .. }
            | Self::Sllw { rs1, .. }
            | Self::Srlw { rs1, .. }
            | Self::Sraw { rs1, .. }
            | Self::Mul { rs1, .. }
            | Self::Mulh { rs1, .. }
            | Self::Mulhsu { rs1, .. }
            | Self::Mulhu { rs1, .. }
            | Self::Div { rs1, .. }
            | Self::Divu { rs1, .. }
            | Self::Rem { rs1, .. }
            | Self::Remu { rs1, .. }
            | Self::Mulw { rs1, .. }
            | Self::Divw { rs1, .. }
            | Self::Divuw { rs1, .. }
            | Self::Remw { rs1, .. }
            | Self::Remuw { rs1, .. }
            | Self::LrW { rs1, .. }
            | Self::ScW { rs1, .. }
            | Self::AmoswapW { rs1, .. }
            | Self::AmoaddW { rs1, .. }
            | Self::AmoxorW { rs1, .. }
            | Self::AmoandW { rs1, .. }
            | Self::AmoorW { rs1, .. }
            | Self::AmominW { rs1, .. }
            | Self::AmomaxW { rs1, .. }
            | Self::AmominuW { rs1, .. }
            | Self::AmomaxuW { rs1, .. }
            | Self::LrD { rs1, .. }
            | Self::ScD { rs1, .. }
            | Self::AmoswapD { rs1, .. }
            | Self::AmoaddD { rs1, .. }
            | Self::AmoxorD { rs1, .. }
            | Self::AmoandD { rs1, .. }
            | Self::AmoorD { rs1, .. }
            | Self::AmominD { rs1, .. }
            | Self::AmomaxD { rs1, .. }
            | Self::AmominuD { rs1, .. }
            | Self::AmomaxuD { rs1, .. }
            | Self::Csrrw { rs1, .. }
            | Self::Csrrs { rs1, .. }
            | Self::Csrrc { rs1, .. }
            | Self::SfenceVma { rs1, .. }
            | Self::AddUw { rs1, .. }
            | Self::Sh1add { rs1, .. }
            | Self::Sh1addUw { rs1, .. }
            | Self::Sh2add { rs1, .. }
            | Self::Sh2addUw { rs1, .. }
            | Self::Sh3add { rs1, .. }
            | Self::Sh3addUw { rs1, .. }
            | Self::SlliUw { rs1, .. }
            | Self::Andn { rs1, .. }
            | Self::Orn { rs1, .. }
            | Self::Xnor { rs1, .. }
            | Self::Max { rs1, .. }
            | Self::Maxu { rs1, .. }
            | Self::Min { rs1, .. }
            | Self::Minu { rs1, .. }
            | Self::Rol { rs1, .. }
            | Self::Rolw { rs1, .. }
            | Self::Ror { rs1, .. }
            | Self::Rorw { rs1, .. }
            | Self::Rori { rs1, .. }
            | Self::Roriw { rs1, .. }
            | Self::Clz { rs1, .. }
            | Self::Clzw { rs1, .. }
            | Self::Ctz { rs1, .. }
            | Self::Ctzw { rs1, .. }
            | Self::Cpop { rs1, .. }
            | Self::Cpopw { rs1, .. }
            | Self::SextB { rs1, .. }
            | Self::SextH { rs1, .. }
            | Self::ZextH { rs1, .. }
            | Self::OrcB { rs1, .. }
            | Self::Rev8 { rs1, .. }
            | Self::CzeroEqz { rs1, .. }
            | Self::CzeroNez { rs1, .. }
            | Self::Bclr { rs1, .. }
            | Self::Bext { rs1, .. }
            | Self::Binv { rs1, .. }
            | Self::Bset { rs1, .. }
            | Self::Bclri { rs1, .. }
            | Self::Bexti { rs1, .. }
            | Self::Binvi { rs1, .. }
            | Self::Bseti { rs1, .. } => Some(rs1),

            Self::Lui { .. }
            | Self::Auipc { .. }
            | Self::Jal { .. }
            | Self::Csrrwi { .. }
            | Self::Csrrsi { .. }
            | Self::Csrrci { .. }
            | Self::Fence
            | Self::FenceI
            | Self::Ecall
            | Self::Ebreak
            | Self::Mret
            | Self::Sret
            | Self::Wfi => None,
        }
    }

    /// 提取指令的第二源寄存器字段 `rs2`（若存在则返回 `Some(rs2)`，否则返回 `None`）。
    #[inline]
    pub const fn rs2(&self) -> Option<u8> {
        match *self {
            Self::Beq { rs2, .. }
            | Self::Bne { rs2, .. }
            | Self::Blt { rs2, .. }
            | Self::Bge { rs2, .. }
            | Self::Bltu { rs2, .. }
            | Self::Bgeu { rs2, .. }
            | Self::Sb { rs2, .. }
            | Self::Sh { rs2, .. }
            | Self::Sw { rs2, .. }
            | Self::Sd { rs2, .. }
            | Self::Add { rs2, .. }
            | Self::Sub { rs2, .. }
            | Self::Sll { rs2, .. }
            | Self::Slt { rs2, .. }
            | Self::Sltu { rs2, .. }
            | Self::Xor { rs2, .. }
            | Self::Srl { rs2, .. }
            | Self::Sra { rs2, .. }
            | Self::Or { rs2, .. }
            | Self::And { rs2, .. }
            | Self::Addw { rs2, .. }
            | Self::Subw { rs2, .. }
            | Self::Sllw { rs2, .. }
            | Self::Srlw { rs2, .. }
            | Self::Sraw { rs2, .. }
            | Self::Mul { rs2, .. }
            | Self::Mulh { rs2, .. }
            | Self::Mulhsu { rs2, .. }
            | Self::Mulhu { rs2, .. }
            | Self::Div { rs2, .. }
            | Self::Divu { rs2, .. }
            | Self::Rem { rs2, .. }
            | Self::Remu { rs2, .. }
            | Self::Mulw { rs2, .. }
            | Self::Divw { rs2, .. }
            | Self::Divuw { rs2, .. }
            | Self::Remw { rs2, .. }
            | Self::Remuw { rs2, .. }
            | Self::ScW { rs2, .. }
            | Self::AmoswapW { rs2, .. }
            | Self::AmoaddW { rs2, .. }
            | Self::AmoxorW { rs2, .. }
            | Self::AmoandW { rs2, .. }
            | Self::AmoorW { rs2, .. }
            | Self::AmominW { rs2, .. }
            | Self::AmomaxW { rs2, .. }
            | Self::AmominuW { rs2, .. }
            | Self::AmomaxuW { rs2, .. }
            | Self::ScD { rs2, .. }
            | Self::AmoswapD { rs2, .. }
            | Self::AmoaddD { rs2, .. }
            | Self::AmoxorD { rs2, .. }
            | Self::AmoandD { rs2, .. }
            | Self::AmoorD { rs2, .. }
            | Self::AmominD { rs2, .. }
            | Self::AmomaxD { rs2, .. }
            | Self::AmominuD { rs2, .. }
            | Self::AmomaxuD { rs2, .. }
            | Self::SfenceVma { rs2, .. }
            | Self::AddUw { rs2, .. }
            | Self::Sh1add { rs2, .. }
            | Self::Sh1addUw { rs2, .. }
            | Self::Sh2add { rs2, .. }
            | Self::Sh2addUw { rs2, .. }
            | Self::Sh3add { rs2, .. }
            | Self::Sh3addUw { rs2, .. }
            | Self::Andn { rs2, .. }
            | Self::Orn { rs2, .. }
            | Self::Xnor { rs2, .. }
            | Self::Max { rs2, .. }
            | Self::Maxu { rs2, .. }
            | Self::Min { rs2, .. }
            | Self::Minu { rs2, .. }
            | Self::Rol { rs2, .. }
            | Self::Rolw { rs2, .. }
            | Self::Ror { rs2, .. }
            | Self::Rorw { rs2, .. }
            | Self::CzeroEqz { rs2, .. }
            | Self::CzeroNez { rs2, .. }
            | Self::Bclr { rs2, .. }
            | Self::Bext { rs2, .. }
            | Self::Binv { rs2, .. }
            | Self::Bset { rs2, .. } => Some(rs2),

            _ => None,
        }
    }
}
