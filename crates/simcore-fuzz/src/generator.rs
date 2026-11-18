//! Constrained-random RV64IMAC + `B` (`Zba`+`Zbb`+`Zbs`) + `Zicond` instruction generator.
//!
//! Inspired by RISCV-DV:
//! - Deterministic [`SplitMix64`] PRNG (zero external crates).
//! - [`seed_edge_prologue`] initializes `x1..x31` with corner values (`0`, `1`, `-1`,
//!   `i64::MIN`, `i64::MAX`, `u64::MAX`, `0x8000_0000`, `0xdead_beef_cafe_babe`, and safe
//!   DRAM scratch bases `x28 = 0x8004_0000`, `x29 = 0x8004_0800`, `x15 = 0x8004_0400`).
//! - Bounded forward-only branches resolved to exact instruction boundaries (no infinite loops).
//! - Safe aligned `Ld/Sd/Lw/Sw/Lhu/Sh/Lbu/Sb` and `AmoaddD/AmoswapW` within `0x8004_0000..0x8004_1000`.
//! - 16-bit RVC compressed instructions (`c.add`, `c.addi`, `c.mv`, `c.li`, `c.ld`, `c.sd`).

use simcore_isa::{encode_u32, Instr};

/// Base physical address of the fuzzer's safe DRAM scratch region.
pub const FUZZ_SCRATCH_BASE: u64 = 0x8004_0000;

/// RVC compressed load/store base address (`x15`) inside the safe DRAM scratch region.
pub const FUZZ_SCRATCH_RVC_BASE: u64 = 0x8004_0400;

/// Secondary DRAM scratch base (`x29`) inside the safe DRAM scratch region.
pub const FUZZ_SCRATCH_MID: u64 = 0x8004_0800;

/// Exclusive upper bound of the fuzzer's safe DRAM scratch region (`4 KiB`).
pub const FUZZ_SCRATCH_END: u64 = 0x8004_1000;

/// Deterministic 64-bit `SplitMix64` PRNG (zero external dependencies).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    /// Creates a new [`SplitMix64`] PRNG initialized with `seed`.
    #[inline]
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Generates the next pseudo-random `u64`.
    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Generates a uniform pseudo-random integer in `0..upper` (returns `0` if `upper == 0`).
    #[inline]
    pub fn next_range(&mut self, upper: u64) -> u64 {
        if upper == 0 {
            return 0;
        }
        self.next_u64() % upper
    }

    /// Picks a pseudo-random element from a non-empty slice.
    #[inline]
    pub fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        let idx = self.next_range(items.len() as u64) as usize;
        &items[idx]
    }
}

/// Emits RV64I instructions to materialize an arbitrary 64-bit `val` into `rd` (`rd != 0`).
fn emit_load_u64(rd: u8, val: u64, out: &mut Vec<u8>) {
    if rd == 0 {
        return;
    }
    let signed_val = val as i64;
    if (-2048..=2047).contains(&signed_val) {
        let w = encode_u32(&Instr::Addi {
            rd,
            rs1: 0,
            imm: signed_val,
        })
        .expect("valid addi imm");
        out.extend_from_slice(&w.to_le_bytes());
        return;
    }

    // Build 64-bit constant cleanly using non-negative 11-bit chunks (9 + 5*11 = 64 bits),
    // avoiding sign-extension surprises from LUI/ADDI on bit 31 or bit 11.
    let top9 = ((val >> 55) & 0x1ff) as i64;
    let w0 = encode_u32(&Instr::Addi {
        rd,
        rs1: 0,
        imm: top9,
    })
    .expect("valid top9 addi");
    out.extend_from_slice(&w0.to_le_bytes());

    for shift in [44u32, 33, 22, 11, 0] {
        let slli = encode_u32(&Instr::Slli {
            rd,
            rs1: rd,
            shamt: 11,
        })
        .expect("valid slli 11");
        out.extend_from_slice(&slli.to_le_bytes());
        let chunk = ((val >> shift) & 0x7ff) as i64;
        if chunk != 0 {
            let ori = encode_u32(&Instr::Ori {
                rd,
                rs1: rd,
                imm: chunk,
            })
            .expect("valid ori chunk");
            out.extend_from_slice(&ori.to_le_bytes());
        }
    }
}

/// Generates a deterministic RV64I prologue initializing `x1..x31` with architectural corner
/// values (`0`, `1`, `-1`, `i64::MIN`, `i64::MAX`, `u64::MAX`, `0x8000_0000`,
/// `0xdead_beef_cafe_babe`, and safe DRAM scratch bases `x15 = 0x8004_0400`,
/// `x28 = 0x8004_0000`, `x29 = 0x8004_0800`).
pub fn seed_edge_prologue() -> Vec<u8> {
    let corner_values: [u64; 32] = [
        0,                       // x0 (hardwired zero)
        0,                       // x1 (ra)
        1,                       // x2 (sp)
        u64::MAX,                // x3 (-1)
        i64::MIN as u64,         // x4 (0x8000_0000_0000_0000)
        i64::MAX as u64,         // x5 (0x7fff_ffff_ffff_ffff)
        0x8000_0000,             // x6 (bit 31 set, zero-extended)
        0xdead_beef_cafe_babe,   // x7 (64-bit bit-pattern)
        0x0000_0000_ffff_ffff,   // x8 (32-bit all ones)
        0xffff_ffff_0000_0000,   // x9 (upper 32 bits set)
        0x0123_4567_89ab_cdef,   // x10 (a0)
        0xfedc_ba98_7654_3210,   // x11 (a1)
        0x0000_0000_0000_0000,   // x12 (a2)
        0x0000_0000_0000_003f,   // x13 (a3: max 6-bit shift)
        0x5555_5555_5555_5555,   // x14 (a4: alternating bits)
        FUZZ_SCRATCH_RVC_BASE,   // x15 (a5: safe RVC scratch base 0x8004_0400)
        0xaaaa_aaaa_aaaa_aaaa,   // x16 (a6: alternating bits inv)
        0x0000_0000_0000_0001,   // x17 (a7)
        0x8000_0000_0000_0001,   // x18
        0x7fff_ffff_ffff_fffe,   // x19
        0x0000_0000_7fff_ffff,   // x20
        0xffff_ffff_8000_0000,   // x21
        0x00ff_00ff_00ff_00ff,   // x22
        0x0f0f_0f0f_0f0f_0f0f,   // x23
        0x0000_0001_0000_0000,   // x24
        0x0000_0000_0000_0007,   // x25
        0x0000_0000_0000_001f,   // x26
        0xffff_ffff_ffff_fffe,   // x27 (-2)
        FUZZ_SCRATCH_BASE,       // x28 (t3: safe DRAM scratch base 0x8004_0000)
        FUZZ_SCRATCH_MID,        // x29 (t4: safe DRAM scratch base 0x8004_0800)
        0x1234_5678_9abc_def0,   // x30
        0xffff_ffff_ffff_ff80,   // x31 (-128)
    ];

    let mut out = Vec::with_capacity(512);
    for (reg, &val) in corner_values.iter().enumerate().skip(1) {
        emit_load_u64(reg as u8, val, &mut out);
    }
    out
}

/// Encodes `c.add rd, rs2` (`rd != 0, rs2 != 0`).
#[inline]
const fn encode_c_add(rd: u8, rs2: u8) -> u16 {
    (0b1001 << 12) | ((rd as u16 & 0x1f) << 7) | ((rs2 as u16 & 0x1f) << 2) | 0b10
}

/// Encodes `c.mv rd, rs2` (`rd != 0, rs2 != 0`).
#[inline]
const fn encode_c_mv(rd: u8, rs2: u8) -> u16 {
    (0b1000 << 12) | ((rd as u16 & 0x1f) << 7) | ((rs2 as u16 & 0x1f) << 2) | 0b10
}

/// Encodes `c.addi rd, imm6` (`rd != 0, imm6 in -32..=31`).
#[inline]
const fn encode_c_addi(rd: u8, imm6: i8) -> u16 {
    let u = (imm6 as i32 as u32) & 0x3f;
    let bit5 = ((u >> 5) & 1) as u16;
    let bits4_0 = (u & 0x1f) as u16;
    (0b000 << 13) | (bit5 << 12) | ((rd as u16 & 0x1f) << 7) | (bits4_0 << 2) | 0b01
}

/// Encodes `c.li rd, imm6` (`rd != 0, imm6 in -32..=31`).
#[inline]
const fn encode_c_li(rd: u8, imm6: i8) -> u16 {
    let u = (imm6 as i32 as u32) & 0x3f;
    let bit5 = ((u >> 5) & 1) as u16;
    let bits4_0 = (u & 0x1f) as u16;
    (0b010 << 13) | (bit5 << 12) | ((rd as u16 & 0x1f) << 7) | (bits4_0 << 2) | 0b01
}

/// Encodes `c.ld rd', offset(rs1')` (`rd', rs1' in 0..8` mapping to `x8..x15`, `offset` 8-byte aligned in `0..=248`).
#[inline]
const fn encode_c_ld(rd_p: u8, rs1_p: u8, offset: u16) -> u16 {
    let off5_3 = (offset >> 3) & 0x7;
    let off7_6 = (offset >> 6) & 0x3;
    (0b011 << 13)
        | (off5_3 << 10)
        | ((rs1_p as u16 & 0x7) << 7)
        | (off7_6 << 5)
        | ((rd_p as u16 & 0x7) << 2)
        | 0b00
}

/// Encodes `c.sd rs2', offset(rs1')` (`rs1', rs2' in 0..8` mapping to `x8..x15`, `offset` 8-byte aligned in `0..=248`).
#[inline]
const fn encode_c_sd(rs1_p: u8, rs2_p: u8, offset: u16) -> u16 {
    let off5_3 = (offset >> 3) & 0x7;
    let off7_6 = (offset >> 6) & 0x3;
    (0b111 << 13)
        | (off5_3 << 10)
        | ((rs1_p as u16 & 0x7) << 7)
        | (off7_6 << 5)
        | ((rs2_p as u16 & 0x7) << 2)
        | 0b00
}

#[derive(Debug, Clone, Copy)]
enum BranchKind {
    Beq,
    Bne,
    Blt,
    Bge,
    Bltu,
    Bgeu,
}

#[derive(Debug, Clone, Copy)]
enum GeneratedOp {
    Word(u32),
    Half(u16),
    Branch {
        kind: BranchKind,
        rs1: u8,
        rs2: u8,
        skip_ops: usize,
    },
}

impl GeneratedOp {
    const fn byte_len(self) -> usize {
        match self {
            Self::Word(_) | Self::Branch { .. } => 4,
            Self::Half(_) => 2,
        }
    }
}

/// General-purpose destination registers that preserve scratch base pointers `x15`, `x28`, `x29`.
const SAFE_RD_POOL: [u8; 28] = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27,
    30, 31,
];

/// Compressed destination registers in `x8..x14` (preserving `x15` as the RVC scratch base).
const SAFE_RVC_RD_PRIME_POOL: [u8; 7] = [0, 1, 2, 3, 4, 5, 6]; // x8..x14

#[inline]
fn pick_rd(rng: &mut SplitMix64) -> u8 {
    *rng.choose(&SAFE_RD_POOL)
}

#[inline]
fn pick_rs(rng: &mut SplitMix64) -> u8 {
    rng.next_range(32) as u8
}

#[inline]
fn pick_rs_nonzero(rng: &mut SplitMix64) -> u8 {
    1 + rng.next_range(31) as u8
}

#[inline]
fn pick_imm12(rng: &mut SplitMix64) -> i64 {
    (rng.next_range(4096) as i64) - 2048
}

#[inline]
fn pick_base_reg(rng: &mut SplitMix64) -> u8 {
    if rng.next_range(2) == 0 {
        28
    } else {
        29
    }
}

fn gen_alu_op(rng: &mut SplitMix64) -> Instr {
    let rd = pick_rd(rng);
    let rs1 = pick_rs(rng);
    let rs2 = pick_rs(rng);
    let imm = pick_imm12(rng);
    let sh6 = rng.next_range(64) as u8;
    let sh5 = rng.next_range(32) as u8;
    match rng.next_range(30) {
        0 => Instr::Add { rd, rs1, rs2 },
        1 => Instr::Sub { rd, rs1, rs2 },
        2 => Instr::Sll { rd, rs1, rs2 },
        3 => Instr::Slt { rd, rs1, rs2 },
        4 => Instr::Sltu { rd, rs1, rs2 },
        5 => Instr::Xor { rd, rs1, rs2 },
        6 => Instr::Srl { rd, rs1, rs2 },
        7 => Instr::Sra { rd, rs1, rs2 },
        8 => Instr::Or { rd, rs1, rs2 },
        9 => Instr::And { rd, rs1, rs2 },
        10 => Instr::Addw { rd, rs1, rs2 },
        11 => Instr::Subw { rd, rs1, rs2 },
        12 => Instr::Sllw { rd, rs1, rs2 },
        13 => Instr::Srlw { rd, rs1, rs2 },
        14 => Instr::Sraw { rd, rs1, rs2 },
        15 => Instr::Addi { rd, rs1, imm },
        16 => Instr::Slti { rd, rs1, imm },
        17 => Instr::Sltiu { rd, rs1, imm },
        18 => Instr::Xori { rd, rs1, imm },
        19 => Instr::Ori { rd, rs1, imm },
        20 => Instr::Andi { rd, rs1, imm },
        21 => Instr::Slli { rd, rs1, shamt: sh6 },
        22 => Instr::Srli { rd, rs1, shamt: sh6 },
        23 => Instr::Srai { rd, rs1, shamt: sh6 },
        24 => Instr::Addiw { rd, rs1, imm },
        25 => Instr::Slliw { rd, rs1, shamt: sh5 },
        26 => Instr::Srliw { rd, rs1, shamt: sh5 },
        27 => Instr::Sraiw { rd, rs1, shamt: sh5 },
        28 => Instr::Lui {
            rd,
            imm: ((rng.next_range(0x1_0000) as i32) << 12) as i64,
        },
        _ => Instr::Auipc {
            rd,
            imm: ((rng.next_range(0x1_0000) as i32) << 12) as i64,
        },
    }
}

fn gen_muldiv_op(rng: &mut SplitMix64) -> Instr {
    let rd = pick_rd(rng);
    let rs1 = pick_rs(rng);
    let rs2 = pick_rs(rng);
    match rng.next_range(13) {
        0 => Instr::Mul { rd, rs1, rs2 },
        1 => Instr::Mulh { rd, rs1, rs2 },
        2 => Instr::Mulhsu { rd, rs1, rs2 },
        3 => Instr::Mulhu { rd, rs1, rs2 },
        4 => Instr::Div { rd, rs1, rs2 },
        5 => Instr::Divu { rd, rs1, rs2 },
        6 => Instr::Rem { rd, rs1, rs2 },
        7 => Instr::Remu { rd, rs1, rs2 },
        8 => Instr::Mulw { rd, rs1, rs2 },
        9 => Instr::Divw { rd, rs1, rs2 },
        10 => Instr::Divuw { rd, rs1, rs2 },
        11 => Instr::Remw { rd, rs1, rs2 },
        _ => Instr::Remuw { rd, rs1, rs2 },
    }
}

fn gen_rva23_op(rng: &mut SplitMix64) -> Instr {
    let rd = pick_rd(rng);
    let rs1 = pick_rs(rng);
    let rs2 = pick_rs(rng);
    let sh6 = rng.next_range(64) as u8;
    let sh5 = rng.next_range(32) as u8;
    match rng.next_range(42) {
        // Zba (8)
        0 => Instr::AddUw { rd, rs1, rs2 },
        1 => Instr::Sh1add { rd, rs1, rs2 },
        2 => Instr::Sh1addUw { rd, rs1, rs2 },
        3 => Instr::Sh2add { rd, rs1, rs2 },
        4 => Instr::Sh2addUw { rd, rs1, rs2 },
        5 => Instr::Sh3add { rd, rs1, rs2 },
        6 => Instr::Sh3addUw { rd, rs1, rs2 },
        7 => Instr::SlliUw { rd, rs1, shamt: sh6 },
        // Zbb (24)
        8 => Instr::Andn { rd, rs1, rs2 },
        9 => Instr::Orn { rd, rs1, rs2 },
        10 => Instr::Xnor { rd, rs1, rs2 },
        11 => Instr::Max { rd, rs1, rs2 },
        12 => Instr::Maxu { rd, rs1, rs2 },
        13 => Instr::Min { rd, rs1, rs2 },
        14 => Instr::Minu { rd, rs1, rs2 },
        15 => Instr::Rol { rd, rs1, rs2 },
        16 => Instr::Rolw { rd, rs1, rs2 },
        17 => Instr::Ror { rd, rs1, rs2 },
        18 => Instr::Rorw { rd, rs1, rs2 },
        19 => Instr::Rori { rd, rs1, shamt: sh6 },
        20 => Instr::Roriw { rd, rs1, shamt: sh5 },
        21 => Instr::Clz { rd, rs1 },
        22 => Instr::Clzw { rd, rs1 },
        23 => Instr::Ctz { rd, rs1 },
        24 => Instr::Ctzw { rd, rs1 },
        25 => Instr::Cpop { rd, rs1 },
        26 => Instr::Cpopw { rd, rs1 },
        27 => Instr::SextB { rd, rs1 },
        28 => Instr::SextH { rd, rs1 },
        29 => Instr::ZextH { rd, rs1 },
        30 => Instr::OrcB { rd, rs1 },
        31 => Instr::Rev8 { rd, rs1 },
        // Zbs (8)
        32 => Instr::Bclr { rd, rs1, rs2 },
        33 => Instr::Bext { rd, rs1, rs2 },
        34 => Instr::Binv { rd, rs1, rs2 },
        35 => Instr::Bset { rd, rs1, rs2 },
        36 => Instr::Bclri { rd, rs1, shamt: sh6 },
        37 => Instr::Bexti { rd, rs1, shamt: sh6 },
        38 => Instr::Binvi { rd, rs1, shamt: sh6 },
        39 => Instr::Bseti { rd, rs1, shamt: sh6 },
        // Zicond (2)
        40 => Instr::CzeroEqz { rd, rs1, rs2 },
        _ => Instr::CzeroNez { rd, rs1, rs2 },
    }
}

fn gen_mem_or_amo_op(rng: &mut SplitMix64) -> Instr {
    let rd = pick_rd(rng);
    let rs2 = pick_rs(rng);
    let base = pick_base_reg(rng);
    let off_slots = (rng.next_range(64) as i64) * 8; // 0..=504 (safe inside 0x8004_0000..0x8004_1000)
    match rng.next_range(10) {
        0 => Instr::Ld {
            rd,
            rs1: base,
            offset: off_slots,
        },
        1 => Instr::Sd {
            rs1: base,
            rs2,
            offset: off_slots,
        },
        2 => Instr::Lw {
            rd,
            rs1: base,
            offset: off_slots + ((rng.next_range(2) as i64) * 4),
        },
        3 => Instr::Sw {
            rs1: base,
            rs2,
            offset: off_slots + ((rng.next_range(2) as i64) * 4),
        },
        4 => Instr::Lhu {
            rd,
            rs1: base,
            offset: off_slots + ((rng.next_range(4) as i64) * 2),
        },
        5 => Instr::Sh {
            rs1: base,
            rs2,
            offset: off_slots + ((rng.next_range(4) as i64) * 2),
        },
        6 => Instr::Lbu {
            rd,
            rs1: base,
            offset: off_slots + (rng.next_range(8) as i64),
        },
        7 => Instr::Sb {
            rs1: base,
            rs2,
            offset: off_slots + (rng.next_range(8) as i64),
        },
        8 => Instr::AmoaddD {
            rd,
            rs1: base,
            rs2,
            aq: false,
            rl: false,
        },
        _ => Instr::AmoswapW {
            rd,
            rs1: base,
            rs2,
            aq: false,
            rl: false,
        },
    }
}

fn gen_rvc_half(rng: &mut SplitMix64) -> u16 {
    let rd = pick_rd(rng);
    let rs2 = pick_rs_nonzero(rng);
    let rd_p = *rng.choose(&SAFE_RVC_RD_PRIME_POOL);
    // x15 is prime index 7 (8 + 7 = 15) and holds FUZZ_SCRATCH_RVC_BASE (0x8004_0400).
    let rvc_base_p = 7u8;
    let offset = (rng.next_range(32) as u16) * 8; // 0..=248
    let mut imm6 = (rng.next_range(64) as i8) - 32;
    if imm6 == 0 {
        imm6 = 1;
    }
    match rng.next_range(6) {
        0 => encode_c_add(rd, rs2),
        1 => encode_c_addi(rd, imm6),
        2 => encode_c_mv(rd, rs2),
        3 => encode_c_li(rd, imm6),
        4 => encode_c_ld(rd_p, rvc_base_p, offset),
        _ => encode_c_sd(rvc_base_p, rd_p, offset),
    }
}

/// Generates a complete constrained-random RV64IMAC + `B` + `Zicond` + RVC fuzz program
/// starting with [`seed_edge_prologue`], followed by `body_len` constrained-random instructions,
/// and terminating cleanly with `ebreak`.
pub fn generate_fuzz_program(seed: u64, body_len: usize) -> Vec<u8> {
    let mut rng = SplitMix64::new(seed);
    let mut ops = Vec::with_capacity(body_len);

    for _ in 0..body_len {
        let cat = rng.next_range(100);
        let op = if cat < 25 {
            GeneratedOp::Word(encode_u32(&gen_alu_op(&mut rng)).expect("valid alu"))
        } else if cat < 38 {
            GeneratedOp::Word(encode_u32(&gen_muldiv_op(&mut rng)).expect("valid muldiv"))
        } else if cat < 63 {
            GeneratedOp::Word(encode_u32(&gen_rva23_op(&mut rng)).expect("valid rva23"))
        } else if cat < 78 {
            GeneratedOp::Word(encode_u32(&gen_mem_or_amo_op(&mut rng)).expect("valid mem/amo"))
        } else if cat < 90 {
            GeneratedOp::Half(gen_rvc_half(&mut rng))
        } else {
            let kind = match rng.next_range(6) {
                0 => BranchKind::Beq,
                1 => BranchKind::Bne,
                2 => BranchKind::Blt,
                3 => BranchKind::Bge,
                4 => BranchKind::Bltu,
                _ => BranchKind::Bgeu,
            };
            GeneratedOp::Branch {
                kind,
                rs1: pick_rs(&mut rng),
                rs2: pick_rs(&mut rng),
                skip_ops: 1 + (rng.next_range(4) as usize),
            }
        };
        ops.push(op);
    }

    // Compute exact byte offsets so forward-only branches always land on valid instruction boundaries.
    let mut offsets = Vec::with_capacity(ops.len() + 1);
    let mut cur = 0usize;
    for op in &ops {
        offsets.push(cur);
        cur += op.byte_len();
    }
    offsets.push(cur); // Epilogue `ebreak` offset

    let mut out = seed_edge_prologue();
    out.reserve(cur + 4);

    for (idx, op) in ops.iter().enumerate() {
        match *op {
            GeneratedOp::Word(w) => out.extend_from_slice(&w.to_le_bytes()),
            GeneratedOp::Half(h) => out.extend_from_slice(&h.to_le_bytes()),
            GeneratedOp::Branch {
                kind,
                rs1,
                rs2,
                skip_ops,
            } => {
                let target_idx = (idx + 1 + skip_ops).min(ops.len());
                let offset = (offsets[target_idx] - offsets[idx]) as i64;
                let instr = match kind {
                    BranchKind::Beq => Instr::Beq { rs1, rs2, offset },
                    BranchKind::Bne => Instr::Bne { rs1, rs2, offset },
                    BranchKind::Blt => Instr::Blt { rs1, rs2, offset },
                    BranchKind::Bge => Instr::Bge { rs1, rs2, offset },
                    BranchKind::Bltu => Instr::Bltu { rs1, rs2, offset },
                    BranchKind::Bgeu => Instr::Bgeu { rs1, rs2, offset },
                };
                let w = encode_u32(&instr).expect("valid forward branch");
                out.extend_from_slice(&w.to_le_bytes());
            }
        }
    }

    let ebreak = encode_u32(&Instr::Ebreak).expect("valid ebreak");
    out.extend_from_slice(&ebreak.to_le_bytes());
    out
}
