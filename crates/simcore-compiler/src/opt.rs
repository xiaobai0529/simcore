//! Phase 3b & 4b: 三地址码（TAC）多遍优化器与 RV64 窥孔优化器 / TAC & RV64 Peephole Optimizer (`opt.rs`)
//!
//! 支持可配置优化等级（`opt_level: 0 | 1 | 2 | 3`）：
//! - `-O0` (`opt_level == 0`)：零优化直通，完整保留原始 TAC 指令与基础指令选择结果，便于教学对比调试。
//! - `-O1` (`opt_level == 1`)：单遍局部常量折叠、代数恒等式化简与乘除强度削减、不可达指令清理、死临时变量消除与基础汇编窥孔优化。
//! - `-O2` (`opt_level == 2`)：多遍不动点迭代优化流水线（跨块单定义常量/拷贝传播 + 块内局部传播、常量条件分支折叠、死分支裁剪、地址偏移合并、完整死代码消除）以及完整 RV64IMAC 窥孔优化（`mv rx, rx` 消除、`li + add -> addi` 12-bit 立即数折叠、栈槽存后即取转发、直落跳转消除）。
//! - `-O3` (`opt_level >= 3`)：**RVA23 前沿架构优化后端**（在保持 `-O0..-O2` 100% RV64IMAC 兼容的基础上，新增局部公共子表达式消除 `CSE`、RVA23 `Zba` 比例变址融合 `sh1add`/`sh2add`/`sh3add`、以及 RVA23 `Zicond` 无分支条件选择 If-Conversion `czero.eqz` + `czero.nez` + `or`）。

use std::collections::{HashMap, HashSet};

use crate::ir::{
    CastKind, LabelId, Operand, SlotId, TacBinOp, TacFunc, TacInstr, TacProgram, TacUnaryOp, VReg,
};

/// 优化器统计计数 / Optimization pass statistics.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OptStats {
    pub folded_constants: usize,
    pub strength_reductions: usize,
    pub propagated_operands: usize,
    pub eliminated_dead_instrs: usize,
    pub cse_eliminations: usize,
    pub zba_fusions: usize,
    pub zicond_conversions: usize,
    pub iterations: usize,
}

/// 对整个 `TacProgram` 按指定 `opt_level` 执行三地址码优化。
/// Optimize all functions in a `TacProgram` at `opt_level` (`0`, `1`, `2`, or `3+` RVA23).
pub fn optimize_ir(program: &mut TacProgram, opt_level: u8) -> OptStats {
    let mut total = OptStats::default();
    if opt_level == 0 {
        return total;
    }

    let max_iters = if opt_level == 1 { 1 } else { 24 };
    for func in &mut program.functions {
        for _ in 0..max_iters {
            total.iterations += 1;
            let mut changed = false;

            if opt_level >= 2 {
                let p = pass_propagate_constants_and_copies(func);
                if p > 0 {
                    total.propagated_operands += p;
                    changed = true;
                }
            }

            let (fc, sr) = pass_fold_and_reduce(func);
            if fc > 0 || sr > 0 {
                total.folded_constants += fc;
                total.strength_reductions += sr;
                changed = true;
            }

            if opt_level >= 3 {
                let zc = pass_zicond_if_conversion(func);
                if zc > 0 {
                    total.zicond_conversions += zc;
                    changed = true;
                }

                let zb = pass_zba_scaled_add_fusion(func);
                if zb > 0 {
                    total.zba_fusions += zb;
                    changed = true;
                }

                let cse = pass_local_cse(func);
                if cse > 0 {
                    total.cse_eliminations += cse;
                    changed = true;
                }
            }

            let u = pass_eliminate_unreachable_and_unused_labels(func);
            if u > 0 {
                total.eliminated_dead_instrs += u;
                changed = true;
            }

            let d = pass_eliminate_dead_defs(func);
            if d > 0 {
                total.eliminated_dead_instrs += d;
                changed = true;
            }

            if !changed {
                break;
            }
        }

        prune_unused_slots(func);
    }

    total
}

// ============================================================================
// Pass 1: 安全跨块单定义常量/拷贝传播 + 基本块局部传播 + 地址偏移折叠
// ============================================================================

fn pass_propagate_constants_and_copies(func: &mut TacFunc) -> usize {
    let mut def_count: HashMap<VReg, usize> = HashMap::new();
    for ins in &func.instrs {
        if let Some(d) = ins.def_vreg() {
            *def_count.entry(d).or_insert(0) += 1;
        }
    }

    // 1. 收集入口基本块（在首条分支/跳转/标号之前）的单次定义支配事实（即使在循环体内也绝对成立）
    let mut dom_val: HashMap<VReg, Operand> = HashMap::new();
    let mut dom_slot_addr: HashMap<VReg, (SlotId, i64)> = HashMap::new();
    let mut dom_glob_addr: HashMap<VReg, (String, i64)> = HashMap::new();

    for ins in &func.instrs {
        match ins {
            TacInstr::Label(_)
            | TacInstr::Jump(_)
            | TacInstr::BrZ { .. }
            | TacInstr::BrNZ { .. }
            | TacInstr::Return(_) => break,
            TacInstr::Copy { dst, src } if def_count.get(dst) == Some(&1) => {
                let resolved = resolve_operand(*src, &dom_val);
                let src_is_immutable = match resolved {
                    Operand::Const(_) => true,
                    Operand::VReg(sv) => sv != *dst && def_count.get(&sv) == Some(&1),
                };
                if src_is_immutable {
                    dom_val.insert(*dst, resolved);
                }
            }
            TacInstr::AddrOfSlot { dst, slot, offset } if def_count.get(dst) == Some(&1) => {
                dom_slot_addr.insert(*dst, (*slot, *offset));
            }
            TacInstr::AddrOfGlobal { dst, name, offset } if def_count.get(dst) == Some(&1) => {
                dom_glob_addr.insert(*dst, (name.clone(), *offset));
            }
            _ => {}
        }
    }

    // 2. 遍历所有指令，维护基本块局部映射并替换源操作数
    let mut block_val: HashMap<VReg, Operand> = HashMap::new();
    let mut block_slot_addr: HashMap<VReg, (SlotId, i64)> = dom_slot_addr.clone();
    let mut block_glob_addr: HashMap<VReg, (String, i64)> = dom_glob_addr.clone();
    let mut block_cast: HashMap<VReg, CastKind> = HashMap::new();
    let mut replacements = 0usize;

    for ins in &mut func.instrs {
        if matches!(ins, TacInstr::Label(_)) {
            block_val.clear();
            block_slot_addr = dom_slot_addr.clone();
            block_glob_addr = dom_glob_addr.clone();
            block_cast.clear();
            continue;
        }

        // 先替换读取操作数
        replacements += rewrite_instr_operands(ins, &dom_val, &block_val);

        // 地址 + 常量偏移合并（支持可交换的 `add addr_v, C` 与 `add C, addr_v`）-> `AddrOfSlot` / `AddrOfGlobal`
        let addr_fold_parts = match ins {
            TacInstr::BinOp {
                dst,
                op: TacBinOp::Add,
                lhs: Operand::VReg(base_v),
                rhs: Operand::Const(delta),
            }
            | TacInstr::BinOp {
                dst,
                op: TacBinOp::Add,
                lhs: Operand::Const(delta),
                rhs: Operand::VReg(base_v),
            } => Some((*dst, *base_v, *delta)),
            _ => None,
        };
        if let Some((d, base_v, delta)) = addr_fold_parts {
            if let Some(&(slot, base_off)) = block_slot_addr.get(&base_v) {
                let combined = base_off.wrapping_add(delta);
                *ins = TacInstr::AddrOfSlot {
                    dst: d,
                    slot,
                    offset: combined,
                };
                replacements += 1;
            } else if let Some((gname, base_off)) = block_glob_addr.get(&base_v).cloned() {
                let combined = base_off.wrapping_add(delta);
                *ins = TacInstr::AddrOfGlobal {
                    dst: d,
                    name: gname,
                    offset: combined,
                };
                replacements += 1;
            }
        }

        // 消除基本块内连续幂等 `Cast(k, Cast(k, v))`
        if let TacInstr::Cast {
            dst,
            kind,
            src: Operand::VReg(sv),
        } = ins
        {
            if block_cast.get(sv) == Some(kind) {
                let d = *dst;
                let s = *sv;
                *ins = TacInstr::Copy {
                    dst: d,
                    src: Operand::VReg(s),
                };
                replacements += 1;
            }
        }

        // 在失效 `dst` 映射之前捕获源操作数已确认的位宽转换属性
        let propagated_cast = match ins {
            TacInstr::Copy {
                src: Operand::VReg(sv),
                ..
            } => block_cast.get(sv).copied(),
            TacInstr::Cast { kind, .. } => Some(*kind),
            _ => None,
        };

        // 若当前指令改写了虚拟寄存器 `d`，先失效所有依赖 `d` 的局部映射关系
        if let Some(d) = ins.def_vreg() {
            block_val.remove(&d);
            block_val.retain(|_, mapped| *mapped != Operand::VReg(d));
            block_slot_addr.remove(&d);
            block_glob_addr.remove(&d);
            block_cast.remove(&d);
        }

        if let (Some(d), Some(k)) = (ins.def_vreg(), propagated_cast) {
            block_cast.insert(d, k);
        }

        match ins {
            TacInstr::Copy { dst, src } => {
                if *src != Operand::VReg(*dst) {
                    block_val.insert(*dst, *src);
                }
            }
            TacInstr::AddrOfSlot { dst, slot, offset } => {
                block_slot_addr.insert(*dst, (*slot, *offset));
            }
            TacInstr::AddrOfGlobal { dst, name, offset } => {
                block_glob_addr.insert(*dst, (name.clone(), *offset));
            }
            _ => {}
        }
    }

    replacements
}

fn resolve_operand(op: Operand, map: &HashMap<VReg, Operand>) -> Operand {
    let mut cur = op;
    for _ in 0..8 {
        if let Operand::VReg(v) = cur {
            if let Some(&next) = map.get(&v) {
                if next != cur {
                    cur = next;
                    continue;
                }
            }
        }
        break;
    }
    cur
}

fn lookup_propagated(
    op: Operand,
    dom_val: &HashMap<VReg, Operand>,
    block_val: &HashMap<VReg, Operand>,
) -> Operand {
    let mut cur = op;
    for _ in 0..8 {
        if let Operand::VReg(v) = cur {
            if let Some(&next) = block_val.get(&v).or_else(|| dom_val.get(&v)) {
                if next != cur {
                    cur = next;
                    continue;
                }
            }
        }
        break;
    }
    cur
}

fn rewrite_op(
    slot: &mut Operand,
    dom_val: &HashMap<VReg, Operand>,
    block_val: &HashMap<VReg, Operand>,
) -> usize {
    let next = lookup_propagated(*slot, dom_val, block_val);
    if next != *slot {
        *slot = next;
        1
    } else {
        0
    }
}

fn rewrite_instr_operands(
    ins: &mut TacInstr,
    dom_val: &HashMap<VReg, Operand>,
    block_val: &HashMap<VReg, Operand>,
) -> usize {
    match ins {
        TacInstr::Copy { src, .. }
        | TacInstr::UnaryOp { src, .. }
        | TacInstr::Cast { src, .. }
        | TacInstr::CsrWrite { src, .. }
        | TacInstr::CsrSet { src, .. }
        | TacInstr::CsrClear { src, .. } => rewrite_op(src, dom_val, block_val),
        TacInstr::BinOp { lhs, rhs, .. } => {
            rewrite_op(lhs, dom_val, block_val) + rewrite_op(rhs, dom_val, block_val)
        }
        TacInstr::ShNAdd { index, base, .. } => {
            rewrite_op(index, dom_val, block_val) + rewrite_op(base, dom_val, block_val)
        }
        TacInstr::Select {
            cond,
            then_val,
            else_val,
            ..
        } => {
            rewrite_op(cond, dom_val, block_val)
                + rewrite_op(then_val, dom_val, block_val)
                + rewrite_op(else_val, dom_val, block_val)
        }
        TacInstr::Load { addr, .. } | TacInstr::VolatileLoad { addr, .. } => {
            rewrite_op(addr, dom_val, block_val)
        }
        TacInstr::Store { addr, src, .. } | TacInstr::VolatileStore { addr, src, .. } => {
            rewrite_op(addr, dom_val, block_val) + rewrite_op(src, dom_val, block_val)
        }
        TacInstr::BrZ { cond, .. } | TacInstr::BrNZ { cond, .. } => {
            rewrite_op(cond, dom_val, block_val)
        }
        TacInstr::Call { args, .. } => args
            .iter_mut()
            .map(|a| rewrite_op(a, dom_val, block_val))
            .sum(),
        TacInstr::Ecall { sysno, args, .. } => {
            let mut n = rewrite_op(sysno, dom_val, block_val);
            for a in args {
                n += rewrite_op(a, dom_val, block_val);
            }
            n
        }
        TacInstr::Return(Some(op)) => rewrite_op(op, dom_val, block_val),
        _ => 0,
    }
}

// ============================================================================
// Pass 2 & 3: 常量折叠、代数恒等式化简与强度削减
// ============================================================================

fn pass_fold_and_reduce(func: &mut TacFunc) -> (usize, usize) {
    let mut folded = 0usize;
    let mut reduced = 0usize;
    let mut new_instrs = Vec::with_capacity(func.instrs.len());

    for ins in func.instrs.drain(..) {
        match ins {
            TacInstr::UnaryOp {
                dst,
                op,
                src: Operand::Const(c),
            } => {
                let uc = c as u64;
                let v = match op {
                    TacUnaryOp::Neg => c.wrapping_neg(),
                    TacUnaryOp::BitNot => !c,
                    TacUnaryOp::LogNot => i64::from(c == 0),
                    TacUnaryOp::Clz => uc.leading_zeros() as i64,
                    TacUnaryOp::Ctz => uc.trailing_zeros() as i64,
                    TacUnaryOp::Cpop => uc.count_ones() as i64,
                    TacUnaryOp::Rev8 => uc.swap_bytes() as i64,
                    TacUnaryOp::OrcB => eval_orc_b(uc) as i64,
                };
                folded += 1;
                new_instrs.push(TacInstr::Copy {
                    dst,
                    src: Operand::Const(v),
                });
            }
            TacInstr::ShNAdd {
                dst,
                shift,
                index: Operand::Const(idx_c),
                base,
            } => {
                let scaled = idx_c.wrapping_shl(shift as u32);
                if let Operand::Const(base_c) = base {
                    folded += 1;
                    new_instrs.push(TacInstr::Copy {
                        dst,
                        src: Operand::Const(base_c.wrapping_add(scaled)),
                    });
                } else if scaled == 0 {
                    reduced += 1;
                    new_instrs.push(TacInstr::Copy { dst, src: base });
                } else {
                    reduced += 1;
                    new_instrs.push(TacInstr::BinOp {
                        dst,
                        op: TacBinOp::Add,
                        lhs: base,
                        rhs: Operand::Const(scaled),
                    });
                }
            }
            TacInstr::Select {
                dst,
                cond: Operand::Const(c),
                then_val,
                else_val,
            } => {
                folded += 1;
                new_instrs.push(TacInstr::Copy {
                    dst,
                    src: if c != 0 { then_val } else { else_val },
                });
            }
            TacInstr::Select {
                dst,
                cond: _,
                then_val,
                else_val,
            } if then_val == else_val => {
                reduced += 1;
                new_instrs.push(TacInstr::Copy {
                    dst,
                    src: then_val,
                });
            }
            TacInstr::Cast {
                dst,
                kind,
                src: Operand::Const(c),
            } => {
                let v = match kind {
                    CastKind::TruncU8 => (c as u8) as i64,
                    CastKind::SextI8 => (c as i8) as i64,
                    CastKind::TruncU16 => (c as u16) as i64,
                    CastKind::SextI16 => (c as i16) as i64,
                    CastKind::TruncU32 => (c as u32) as i64,
                    CastKind::SextI32 => (c as i32) as i64,
                    CastKind::Noop64 => c,
                };
                folded += 1;
                new_instrs.push(TacInstr::Copy {
                    dst,
                    src: Operand::Const(v),
                });
            }
            TacInstr::Cast {
                dst,
                kind: CastKind::Noop64,
                src,
            } => {
                reduced += 1;
                new_instrs.push(TacInstr::Copy { dst, src });
            }
            TacInstr::BinOp {
                dst,
                op,
                lhs: Operand::Const(a),
                rhs: Operand::Const(b),
            } => {
                if let Some(res) = eval_const_binop(op, a, b) {
                    folded += 1;
                    new_instrs.push(TacInstr::Copy {
                        dst,
                        src: Operand::Const(res),
                    });
                } else {
                    new_instrs.push(TacInstr::BinOp {
                        dst,
                        op,
                        lhs: Operand::Const(a),
                        rhs: Operand::Const(b),
                    });
                }
            }
            TacInstr::BinOp { dst, op, lhs, rhs } => {
                if let Some(simplified) = simplify_algebraic_or_strength(dst, op, lhs, rhs) {
                    reduced += 1;
                    new_instrs.push(simplified);
                } else {
                    new_instrs.push(TacInstr::BinOp { dst, op, lhs, rhs });
                }
            }
            TacInstr::BrZ {
                cond: Operand::Const(c),
                target,
            } => {
                folded += 1;
                if c == 0 {
                    new_instrs.push(TacInstr::Jump(target));
                }
            }
            TacInstr::BrNZ {
                cond: Operand::Const(c),
                target,
            } => {
                folded += 1;
                if c != 0 {
                    new_instrs.push(TacInstr::Jump(target));
                }
            }
            other => new_instrs.push(other),
        }
    }

    func.instrs = new_instrs;
    (folded, reduced)
}

fn eval_const_binop(op: TacBinOp, a: i64, b: i64) -> Option<i64> {
    let ua = a as u64;
    let ub = b as u64;
    let sh = (ub & 63) as u32;
    match op {
        TacBinOp::Add => Some(a.wrapping_add(b)),
        TacBinOp::Sub => Some(a.wrapping_sub(b)),
        TacBinOp::Mul => Some(a.wrapping_mul(b)),
        TacBinOp::SDiv => {
            if b == 0 {
                None
            } else {
                Some(a.wrapping_div(b))
            }
        }
        TacBinOp::UDiv => {
            if ub == 0 {
                None
            } else {
                Some(ua.wrapping_div(ub) as i64)
            }
        }
        TacBinOp::SRem => {
            if b == 0 {
                None
            } else {
                Some(a.wrapping_rem(b))
            }
        }
        TacBinOp::URem => {
            if ub == 0 {
                None
            } else {
                Some(ua.wrapping_rem(ub) as i64)
            }
        }
        TacBinOp::And => Some(a & b),
        TacBinOp::Or => Some(a | b),
        TacBinOp::Xor => Some(a ^ b),
        TacBinOp::Shl => Some(a.wrapping_shl(sh)),
        TacBinOp::Shr => Some(a.wrapping_shr(sh)),
        TacBinOp::LShr => Some(ua.wrapping_shr(sh) as i64),
        TacBinOp::Eq => Some(i64::from(a == b)),
        TacBinOp::Ne => Some(i64::from(a != b)),
        TacBinOp::Slt => Some(i64::from(a < b)),
        TacBinOp::Sltu => Some(i64::from(ua < ub)),
        TacBinOp::Sle => Some(i64::from(a <= b)),
        TacBinOp::Ule => Some(i64::from(ua <= ub)),
        TacBinOp::Sgt => Some(i64::from(a > b)),
        TacBinOp::Ugt => Some(i64::from(ua > ub)),
        TacBinOp::Sge => Some(i64::from(a >= b)),
        TacBinOp::Uge => Some(i64::from(ua >= ub)),
        TacBinOp::SMin => Some(a.min(b)),
        TacBinOp::UMin => Some(ua.min(ub) as i64),
        TacBinOp::SMax => Some(a.max(b)),
        TacBinOp::UMax => Some(ua.max(ub) as i64),
        TacBinOp::BSet => Some((ua | (1u64.wrapping_shl(sh))) as i64),
        TacBinOp::BClr => Some((ua & !(1u64.wrapping_shl(sh))) as i64),
        TacBinOp::BInv => Some((ua ^ (1u64.wrapping_shl(sh))) as i64),
        TacBinOp::BExt => Some(((ua.wrapping_shr(sh)) & 1) as i64),
    }
}

fn eval_orc_b(val: u64) -> u64 {
    let mut out = 0u64;
    for byte_idx in 0..8 {
        if ((val >> (byte_idx * 8)) & 0xFF) != 0 {
            out |= 0xFFu64 << (byte_idx * 8);
        }
    }
    out
}

fn log2_positive_pow2(c: i64) -> Option<i64> {
    if c > 1 {
        let u = c as u64;
        if u.is_power_of_two() {
            return Some(u.trailing_zeros() as i64);
        }
    }
    None
}

fn simplify_algebraic_or_strength(
    dst: VReg,
    op: TacBinOp,
    lhs: Operand,
    rhs: Operand,
) -> Option<TacInstr> {
    match (op, lhs, rhs) {
        // x + 0 -> x, 0 + x -> x
        (TacBinOp::Add, x, Operand::Const(0)) | (TacBinOp::Add, Operand::Const(0), x) => {
            Some(TacInstr::Copy { dst, src: x })
        }
        // x - 0 -> x
        (TacBinOp::Sub, x, Operand::Const(0)) => Some(TacInstr::Copy { dst, src: x }),
        // 0 - x -> -x
        (TacBinOp::Sub, Operand::Const(0), x) => Some(TacInstr::UnaryOp {
            dst,
            op: TacUnaryOp::Neg,
            src: x,
        }),
        // x - x -> 0
        (TacBinOp::Sub, a, b) if a == b => Some(TacInstr::Copy {
            dst,
            src: Operand::Const(0),
        }),
        // x * 0 -> 0, 0 * x -> 0
        (TacBinOp::Mul, _, Operand::Const(0)) | (TacBinOp::Mul, Operand::Const(0), _) => {
            Some(TacInstr::Copy {
                dst,
                src: Operand::Const(0),
            })
        }
        // x * 1 -> x, 1 * x -> x
        (TacBinOp::Mul, x, Operand::Const(1)) | (TacBinOp::Mul, Operand::Const(1), x) => {
            Some(TacInstr::Copy { dst, src: x })
        }
        // x * (-1) -> -x
        (TacBinOp::Mul, x, Operand::Const(-1)) | (TacBinOp::Mul, Operand::Const(-1), x) => {
            Some(TacInstr::UnaryOp {
                dst,
                op: TacUnaryOp::Neg,
                src: x,
            })
        }
        // 乘法强度削减：x * 2^k -> x << k
        (TacBinOp::Mul, x, Operand::Const(c)) if log2_positive_pow2(c).is_some() => {
            let k = log2_positive_pow2(c).unwrap();
            Some(TacInstr::BinOp {
                dst,
                op: TacBinOp::Shl,
                lhs: x,
                rhs: Operand::Const(k),
            })
        }
        (TacBinOp::Mul, Operand::Const(c), x) if log2_positive_pow2(c).is_some() => {
            let k = log2_positive_pow2(c).unwrap();
            Some(TacInstr::BinOp {
                dst,
                op: TacBinOp::Shl,
                lhs: x,
                rhs: Operand::Const(k),
            })
        }
        // x / 1 -> x
        (TacBinOp::SDiv | TacBinOp::UDiv, x, Operand::Const(1)) => {
            Some(TacInstr::Copy { dst, src: x })
        }
        // 无符号除法强度削减：x /u 2^k -> x >>u k
        (TacBinOp::UDiv, x, Operand::Const(c)) if log2_positive_pow2(c).is_some() => {
            let k = log2_positive_pow2(c).unwrap();
            Some(TacInstr::BinOp {
                dst,
                op: TacBinOp::LShr,
                lhs: x,
                rhs: Operand::Const(k),
            })
        }
        // x % 1 -> 0
        (TacBinOp::SRem | TacBinOp::URem, _, Operand::Const(1)) => Some(TacInstr::Copy {
            dst,
            src: Operand::Const(0),
        }),
        // 无符号取模强度削减：x %u 2^k -> x & (2^k - 1)
        (TacBinOp::URem, x, Operand::Const(c)) if log2_positive_pow2(c).is_some() => {
            Some(TacInstr::BinOp {
                dst,
                op: TacBinOp::And,
                lhs: x,
                rhs: Operand::Const(c - 1),
            })
        }
        // 位运算恒等式
        (TacBinOp::And, _, Operand::Const(0)) | (TacBinOp::And, Operand::Const(0), _) => {
            Some(TacInstr::Copy {
                dst,
                src: Operand::Const(0),
            })
        }
        (TacBinOp::And, x, Operand::Const(-1)) | (TacBinOp::And, Operand::Const(-1), x) => {
            Some(TacInstr::Copy { dst, src: x })
        }
        (TacBinOp::And, a, b)
        | (TacBinOp::Or, a, b)
        | (TacBinOp::SMin, a, b)
        | (TacBinOp::UMin, a, b)
        | (TacBinOp::SMax, a, b)
        | (TacBinOp::UMax, a, b)
            if a == b =>
        {
            Some(TacInstr::Copy { dst, src: a })
        }
        (TacBinOp::Or, x, Operand::Const(0))
        | (TacBinOp::Or, Operand::Const(0), x)
        | (TacBinOp::Xor, x, Operand::Const(0))
        | (TacBinOp::Xor, Operand::Const(0), x) => Some(TacInstr::Copy { dst, src: x }),
        (TacBinOp::Xor, a, b) if a == b => Some(TacInstr::Copy {
            dst,
            src: Operand::Const(0),
        }),
        (TacBinOp::Shl | TacBinOp::Shr | TacBinOp::LShr, x, Operand::Const(0)) => {
            Some(TacInstr::Copy { dst, src: x })
        }
        // 自身比较恒等式
        (
            TacBinOp::Eq | TacBinOp::Sle | TacBinOp::Ule | TacBinOp::Sge | TacBinOp::Uge,
            a,
            b,
        ) if a == b => Some(TacInstr::Copy {
            dst,
            src: Operand::Const(1),
        }),
        (
            TacBinOp::Ne | TacBinOp::Slt | TacBinOp::Sltu | TacBinOp::Sgt | TacBinOp::Ugt,
            a,
            b,
        ) if a == b => Some(TacInstr::Copy {
            dst,
            src: Operand::Const(0),
        }),
        _ => None,
    }
}

// ============================================================================
// Pass 4: 不可达指令清理、直落跳转消除与悬空标号裁剪
// ============================================================================

fn pass_eliminate_unreachable_and_unused_labels(func: &mut TacFunc) -> usize {
    let before = func.instrs.len();

    // 1. 删除无条件 `Jump` 或 `Return` 之后直到下一个 `Label` 之前的不可达指令
    let mut reachable = Vec::with_capacity(func.instrs.len());
    let mut dead_after_terminator = false;
    for ins in func.instrs.drain(..) {
        if matches!(ins, TacInstr::Label(_)) {
            dead_after_terminator = false;
            reachable.push(ins);
            continue;
        }
        if dead_after_terminator {
            continue;
        }
        if matches!(ins, TacInstr::Jump(_) | TacInstr::Return(_)) {
            dead_after_terminator = true;
        }
        reachable.push(ins);
    }

    // 2. 消除直落跳转：`Jump(L)` 紧跟 `Label(L)`
    let mut no_fallthrough = Vec::with_capacity(reachable.len());
    let mut i = 0;
    while i < reachable.len() {
        if let TacInstr::Jump(target) = &reachable[i] {
            if matches!(reachable.get(i + 1), Some(TacInstr::Label(lbl)) if lbl == target) {
                i += 1;
                continue;
            }
        }
        no_fallthrough.push(reachable[i].clone());
        i += 1;
    }

    // 3. 移除没有任何跳转指令引用的孤立 `Label`
    let mut referenced_labels: HashSet<LabelId> = HashSet::new();
    for ins in &no_fallthrough {
        match ins {
            TacInstr::Jump(l) | TacInstr::BrZ { target: l, .. } | TacInstr::BrNZ { target: l, .. } => {
                referenced_labels.insert(*l);
            }
            _ => {}
        }
    }

    no_fallthrough.retain(|ins| match ins {
        TacInstr::Label(l) => referenced_labels.contains(l),
        _ => true,
    });

    func.instrs = no_fallthrough;
    before.saturating_sub(func.instrs.len())
}

// ============================================================================
// Pass 5: 死临时变量与无副作用死定义消除（不动点迭代）
// ============================================================================

fn pass_eliminate_dead_defs(func: &mut TacFunc) -> usize {
    let mut removed_total = 0usize;

    loop {
        let mut used: HashSet<VReg> = HashSet::new();
        for ins in &func.instrs {
            collect_used_vregs(ins, &mut used);
        }

        // 先清除有副作用指令上未被读取的可选 `dst: Some(v)`
        for ins in &mut func.instrs {
            match ins {
                TacInstr::Call { dst, .. }
                | TacInstr::CsrWrite { dst, .. }
                | TacInstr::CsrSet { dst, .. }
                | TacInstr::CsrClear { dst, .. }
                | TacInstr::Ecall { dst, .. } => {
                    if let Some(v) = dst {
                        if !used.contains(v) {
                            *dst = None;
                        }
                    }
                }
                _ => {}
            }
        }

        let prev_len = func.instrs.len();
        func.instrs.retain(|ins| {
            // 消除自拷贝 `%v = copy %v`
            if let TacInstr::Copy {
                dst,
                src: Operand::VReg(sv),
            } = ins
            {
                if dst == sv {
                    return false;
                }
            }
            if ins.has_side_effects() {
                return true;
            }
            if let Some(d) = ins.def_vreg() {
                used.contains(&d)
            } else {
                true
            }
        });

        let delta = prev_len - func.instrs.len();
        removed_total += delta;
        if delta == 0 {
            break;
        }
    }

    removed_total
}

fn collect_used_vregs(ins: &TacInstr, used: &mut HashSet<VReg>) {
    let mut mark = |op: &Operand| {
        if let Operand::VReg(v) = op {
            used.insert(*v);
        }
    };
    match ins {
        TacInstr::Copy { src, .. }
        | TacInstr::UnaryOp { src, .. }
        | TacInstr::Cast { src, .. }
        | TacInstr::CsrWrite { src, .. }
        | TacInstr::CsrSet { src, .. }
        | TacInstr::CsrClear { src, .. } => mark(src),
        TacInstr::BinOp { lhs, rhs, .. } => {
            mark(lhs);
            mark(rhs);
        }
        TacInstr::ShNAdd { index, base, .. } => {
            mark(index);
            mark(base);
        }
        TacInstr::Select {
            cond,
            then_val,
            else_val,
            ..
        } => {
            mark(cond);
            mark(then_val);
            mark(else_val);
        }
        TacInstr::Load { addr, .. } | TacInstr::VolatileLoad { addr, .. } => mark(addr),
        TacInstr::Store { addr, src, .. } | TacInstr::VolatileStore { addr, src, .. } => {
            mark(addr);
            mark(src);
        }
        TacInstr::BrZ { cond, .. } | TacInstr::BrNZ { cond, .. } => mark(cond),
        TacInstr::Call { args, .. } => {
            for a in args {
                mark(a);
            }
        }
        TacInstr::Ecall { sysno, args, .. } => {
            mark(sysno);
            for a in args {
                mark(a);
            }
        }
        TacInstr::Return(Some(op)) => mark(op),
        _ => {}
    }
}

fn prune_unused_slots(func: &mut TacFunc) {
    let mut live_slots = HashSet::new();
    for ins in &func.instrs {
        if let TacInstr::AddrOfSlot { slot, .. } = ins {
            live_slots.insert(*slot);
        }
    }
    func.slots.retain(|s| live_slots.contains(&s.id));
}

// ============================================================================
// Pass 6 (-O3 RVA23): `Zicond` 无分支条件选择 If-Conversion (`Select`)
// ============================================================================

/// 将无副作用且绝不触发异常的分支菱形（`cond ? a : b` 或简单 `if-else` 赋值）转换为单条 `TacInstr::Select`。
fn pass_zicond_if_conversion(func: &mut TacFunc) -> usize {
    let mut label_refs: HashMap<LabelId, usize> = HashMap::new();
    for ins in &func.instrs {
        match ins {
            TacInstr::Jump(l) | TacInstr::BrZ { target: l, .. } | TacInstr::BrNZ { target: l, .. } => {
                *label_refs.entry(*l).or_insert(0) += 1;
            }
            _ => {}
        }
    }

    let mut conversions = 0usize;
    let mut out = Vec::with_capacity(func.instrs.len());
    let mut i = 0usize;

    while i < func.instrs.len() {
        if let TacInstr::BrZ {
            cond,
            target: lbl_else,
        } = func.instrs[i]
        {
            if label_refs.get(&lbl_else) == Some(&1) {
                if let Some((end_idx, hoisted_then, hoisted_else, select_ins)) =
                    try_match_zicond_diamond(&func.instrs, i, cond, lbl_else, &label_refs)
                {
                    out.extend(hoisted_then);
                    out.extend(hoisted_else);
                    out.push(select_ins);
                    conversions += 1;
                    i = end_idx + 1;
                    continue;
                }
            }
        }
        out.push(func.instrs[i].clone());
        i += 1;
    }

    func.instrs = out;
    conversions
}

fn try_match_zicond_diamond(
    instrs: &[TacInstr],
    br_idx: usize,
    cond: Operand,
    lbl_else: LabelId,
    label_refs: &HashMap<LabelId, usize>,
) -> Option<(usize, Vec<TacInstr>, Vec<TacInstr>, TacInstr)> {
    // 定位 `Jump(lbl_end)`，紧随其后必须是 `Label(lbl_else)`
    let mut j_idx = None;
    for (idx, ins) in instrs.iter().enumerate().skip(br_idx + 1) {
        match ins {
            TacInstr::Jump(_) => {
                j_idx = Some(idx);
                break;
            }
            TacInstr::Label(_) | TacInstr::BrZ { .. } | TacInstr::BrNZ { .. } | TacInstr::Return(_) => {
                return None;
            }
            _ => {}
        }
    }
    let j_idx = j_idx?;
    if j_idx < br_idx + 2 {
        return None;
    }
    let TacInstr::Jump(lbl_end) = instrs[j_idx] else {
        return None;
    };
    if label_refs.get(&lbl_end) != Some(&1) {
        return None;
    }
    if instrs.get(j_idx + 1) != Some(&TacInstr::Label(lbl_else)) {
        return None;
    }

    // 定位 `Label(lbl_end)`
    let mut end_idx = None;
    for (idx, ins) in instrs.iter().enumerate().skip(j_idx + 2) {
        match ins {
            TacInstr::Label(l) if *l == lbl_end => {
                end_idx = Some(idx);
                break;
            }
            TacInstr::Label(_) | TacInstr::Jump(_) | TacInstr::BrZ { .. } | TacInstr::BrNZ { .. } | TacInstr::Return(_) => {
                return None;
            }
            _ => {}
        }
    }
    let end_idx = end_idx?;
    if end_idx < j_idx + 3 {
        return None;
    }

    let TacInstr::Copy {
        dst: res_t,
        src: then_val,
    } = instrs[j_idx - 1]
    else {
        return None;
    };
    let TacInstr::Copy {
        dst: res_e,
        src: else_val,
    } = instrs[end_idx - 1]
    else {
        return None;
    };
    if res_t != res_e {
        return None;
    }
    let res = res_t;

    let then_prefix = &instrs[br_idx + 1..j_idx - 1];
    let else_prefix = &instrs[j_idx + 2..end_idx - 1];

    if !then_prefix.iter().all(is_safe_to_speculate_for_zicond)
        || !else_prefix.iter().all(is_safe_to_speculate_for_zicond)
    {
        return None;
    }

    let mut then_defs = HashSet::new();
    for ins in then_prefix {
        if let Some(d) = ins.def_vreg() {
            if d == res || Operand::VReg(d) == cond {
                return None;
            }
            then_defs.insert(d);
        }
    }

    let mut else_defs = HashSet::new();
    let mut else_uses = HashSet::new();
    for ins in else_prefix {
        collect_used_vregs(ins, &mut else_uses);
        if let Some(d) = ins.def_vreg() {
            if d == res || Operand::VReg(d) == cond || then_defs.contains(&d) {
                return None;
            }
            else_defs.insert(d);
        }
    }
    if let Operand::VReg(ev) = else_val {
        else_uses.insert(ev);
    }

    // 确保 `then_prefix` 与 `else_prefix` 无交叉写读冲突
    if else_uses.iter().any(|u| then_defs.contains(u)) {
        return None;
    }
    if let Operand::VReg(tv) = then_val {
        if else_defs.contains(&tv) {
            return None;
        }
    }

    Some((
        end_idx,
        then_prefix.to_vec(),
        else_prefix.to_vec(),
        TacInstr::Select {
            dst: res,
            cond,
            then_val,
            else_val,
        },
    ))
}

fn is_safe_to_speculate_for_zicond(ins: &TacInstr) -> bool {
    match ins {
        TacInstr::Copy { .. }
        | TacInstr::UnaryOp { .. }
        | TacInstr::Cast { .. }
        | TacInstr::AddrOfSlot { .. }
        | TacInstr::AddrOfGlobal { .. }
        | TacInstr::ShNAdd { .. }
        | TacInstr::Select { .. } => true,
        TacInstr::BinOp { op, rhs, .. } => match op {
            TacBinOp::SDiv | TacBinOp::UDiv | TacBinOp::SRem | TacBinOp::URem => {
                matches!(rhs, Operand::Const(c) if *c != 0)
            }
            _ => true,
        },
        // 严禁投机提升可能空指针解引用的 `Load` 或有副作用指令
        _ => false,
    }
}

// ============================================================================
// Pass 7 (-O3 RVA23): `Zba` 比例变址乘加融合 (`sh1add` / `sh2add` / `sh3add`)
// ============================================================================

/// 识别 `scaled = shl idx, (1|2|3)`（或 `mul idx, (2|4|8)`）与 `add base, scaled`，融合为单条 `ShNAdd`。
fn pass_zba_scaled_add_fusion(func: &mut TacFunc) -> usize {
    let mut def_count: HashMap<VReg, usize> = HashMap::new();
    for ins in &func.instrs {
        if let Some(d) = ins.def_vreg() {
            *def_count.entry(d).or_insert(0) += 1;
        }
    }

    // 记录同一基本块内（或全局单次定义）的 `v_scaled -> (idx_op, shift)`
    let mut dom_shifts: HashMap<VReg, (Operand, u8)> = HashMap::new();
    for ins in &func.instrs {
        match ins {
            TacInstr::Label(_)
            | TacInstr::Jump(_)
            | TacInstr::BrZ { .. }
            | TacInstr::BrNZ { .. }
            | TacInstr::Return(_) => break,
            _ => {
                if let Some((dst, idx, sh)) = extract_zba_shift_def(ins) {
                    let idx_immutable = match idx {
                        Operand::Const(_) => false,
                        Operand::VReg(iv) => def_count.get(&iv) == Some(&1),
                    };
                    if def_count.get(&dst) == Some(&1) && idx_immutable {
                        dom_shifts.insert(dst, (idx, sh));
                    }
                }
            }
        }
    }

    let mut block_shifts = dom_shifts.clone();
    let mut fusions = 0usize;

    for ins in &mut func.instrs {
        if matches!(ins, TacInstr::Label(_)) {
            block_shifts = dom_shifts.clone();
            continue;
        }

        if let TacInstr::BinOp {
            dst,
            op: TacBinOp::Add,
            lhs,
            rhs,
        } = *ins
        {
            let matched = match (lhs, rhs) {
                (base, Operand::VReg(sv)) if block_shifts.contains_key(&sv) => {
                    let (idx, sh) = block_shifts[&sv];
                    Some((idx, sh, base))
                }
                (Operand::VReg(sv), base) if block_shifts.contains_key(&sv) => {
                    let (idx, sh) = block_shifts[&sv];
                    Some((idx, sh, base))
                }
                _ => None,
            };

            if let Some((index, shift, base)) = matched {
                *ins = TacInstr::ShNAdd {
                    dst,
                    shift,
                    index,
                    base,
                };
                fusions += 1;
            }
        }

        if let Some(d) = ins.def_vreg() {
            block_shifts.remove(&d);
            block_shifts.retain(|_, (idx_op, _)| *idx_op != Operand::VReg(d));
        }

        if let Some((dst, idx, sh)) = extract_zba_shift_def(ins) {
            if !matches!(idx, Operand::Const(_)) && idx != Operand::VReg(dst) {
                block_shifts.insert(dst, (idx, sh));
            }
        }
    }

    fusions
}

fn extract_zba_shift_def(ins: &TacInstr) -> Option<(VReg, Operand, u8)> {
    match ins {
        TacInstr::BinOp {
            dst,
            op: TacBinOp::Shl,
            lhs: idx,
            rhs: Operand::Const(sh @ 1..=3),
        } => Some((*dst, *idx, *sh as u8)),
        TacInstr::BinOp {
            dst,
            op: TacBinOp::Mul,
            lhs: idx,
            rhs: Operand::Const(scale),
        }
        | TacInstr::BinOp {
            dst,
            op: TacBinOp::Mul,
            lhs: Operand::Const(scale),
            rhs: idx,
        } => match *scale {
            2 => Some((*dst, *idx, 1)),
            4 => Some((*dst, *idx, 2)),
            8 => Some((*dst, *idx, 3)),
            _ => None,
        },
        _ => None,
    }
}

// ============================================================================
// Pass 8 (-O3): 基本块局部公共子表达式消除 / Local Common Subexpression Elimination (CSE)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum CseKey {
    BinOp {
        op: TacBinOp,
        lhs: Operand,
        rhs: Operand,
    },
    UnaryOp {
        op: TacUnaryOp,
        src: Operand,
    },
    Cast {
        kind: CastKind,
        src: Operand,
    },
    AddrOfSlot {
        slot: SlotId,
        offset: i64,
    },
    AddrOfGlobal {
        name: String,
        offset: i64,
    },
    ShNAdd {
        shift: u8,
        index: Operand,
        base: Operand,
    },
    Select {
        cond: Operand,
        then_val: Operand,
        else_val: Operand,
    },
}

impl CseKey {
    fn from_instr(ins: &TacInstr) -> Option<Self> {
        match ins {
            TacInstr::BinOp { op, lhs, rhs, .. } => {
                let (l, r) = if op.is_commutative() && rhs < lhs {
                    (*rhs, *lhs)
                } else {
                    (*lhs, *rhs)
                };
                Some(CseKey::BinOp {
                    op: *op,
                    lhs: l,
                    rhs: r,
                })
            }
            TacInstr::UnaryOp { op, src, .. } => Some(CseKey::UnaryOp { op: *op, src: *src }),
            TacInstr::Cast { kind, src, .. } => Some(CseKey::Cast {
                kind: *kind,
                src: *src,
            }),
            TacInstr::AddrOfSlot { slot, offset, .. } => Some(CseKey::AddrOfSlot {
                slot: *slot,
                offset: *offset,
            }),
            TacInstr::AddrOfGlobal { name, offset, .. } => Some(CseKey::AddrOfGlobal {
                name: name.clone(),
                offset: *offset,
            }),
            TacInstr::ShNAdd {
                shift, index, base, ..
            } => Some(CseKey::ShNAdd {
                shift: *shift,
                index: *index,
                base: *base,
            }),
            TacInstr::Select {
                cond,
                then_val,
                else_val,
                ..
            } => Some(CseKey::Select {
                cond: *cond,
                then_val: *then_val,
                else_val: *else_val,
            }),
            _ => None,
        }
    }

    fn references_vreg(&self, v: VReg) -> bool {
        let target = Operand::VReg(v);
        match self {
            CseKey::BinOp { lhs, rhs, .. } => *lhs == target || *rhs == target,
            CseKey::UnaryOp { src, .. } | CseKey::Cast { src, .. } => *src == target,
            CseKey::AddrOfSlot { .. } | CseKey::AddrOfGlobal { .. } => false,
            CseKey::ShNAdd { index, base, .. } => *index == target || *base == target,
            CseKey::Select {
                cond,
                then_val,
                else_val,
            } => *cond == target || *then_val == target || *else_val == target,
        }
    }
}

fn pass_local_cse(func: &mut TacFunc) -> usize {
    let mut table: HashMap<CseKey, VReg> = HashMap::new();
    let mut eliminated = 0usize;

    for ins in &mut func.instrs {
        if matches!(ins, TacInstr::Label(_)) {
            table.clear();
            continue;
        }

        let key_opt = CseKey::from_instr(ins);
        let def_opt = ins.def_vreg();

        if let (Some(key), Some(dst)) = (key_opt, def_opt) {
            if let Some(&existing_vreg) = table.get(&key) {
                if existing_vreg != dst {
                    // 先失效对 `dst` 的旧引用，再将重复计算替换为轻量的寄存器拷贝
                    table.retain(|k, &mut v| v != dst && !k.references_vreg(dst));
                    *ins = TacInstr::Copy {
                        dst,
                        src: Operand::VReg(existing_vreg),
                    };
                    eliminated += 1;
                    continue;
                }
            }

            table.retain(|k, &mut v| v != dst && !k.references_vreg(dst));
            if !key.references_vreg(dst) {
                table.insert(key, dst);
            }
            continue;
        }

        if let Some(dst) = def_opt {
            table.retain(|k, &mut v| v != dst && !k.references_vreg(dst));
        }
    }

    eliminated
}

// ============================================================================
// Phase 4b: RV64 汇编级窥孔优化器 / RV64 Assembly Peephole Optimizer
// ============================================================================

/// 对生成的 RV64 汇编文本执行窥孔优化：
/// - 消除冗余移动指令 `mv rx, rx` 与空加指令 `addi rx, rx, 0`
/// - 将临时寄存器小立即数加载与算术/移位合并：`li t1, imm` + `add rd, rs, t1` -> `addi rd, rs, imm`（当 `imm` 在 `-2048..=2047` 范围内）
/// - 消除同栈槽紧邻存后即取冗余：`sd r1, off(s0)` + `ld r1, off(s0)` -> 移除多余 `ld`
/// - 消除紧邻目标标号前的直落 `j .L...`
pub fn peephole_optimize_asm(asm: &str, opt_level: u8) -> String {
    if opt_level == 0 {
        return asm.to_string();
    }

    let mut lines: Vec<String> = asm.lines().map(ToString::to_string).collect();
    let max_rounds = if opt_level == 1 { 1 } else { 3 };

    for _ in 0..max_rounds {
        let mut out: Vec<String> = Vec::with_capacity(lines.len());
        let mut i = 0;

        while i < lines.len() {
            let cur_trim = lines[i].trim();

            // 1. 消除 `mv rx, rx`
            if let Some((rd, rs)) = parse_two_op_insn(cur_trim, "mv") {
                if rd == rs {
                    i += 1;
                    continue;
                }
            }

            // 2. 消除 `addi rx, rx, 0`
            if let Some((rd, rs, imm_str)) = parse_three_op_insn(cur_trim, "addi") {
                if rd == rs && parse_i64_imm(imm_str) == Some(0) {
                    i += 1;
                    continue;
                }
            }

            // 3. 折叠 `li tmp, IMM` + `add/sub/and/or/xor/slt/sltu/sll/srl/sra rd, rs, tmp`
            //    注意：当 `rd != li_reg` 时（如 `li t6, 2048` + `sub sp, sp, t6` 后紧跟 `add s0, sp, t6`），
            //    必须验证 `li_reg` 在后续指令被覆写或函数返回前不再被读取！
            if i + 1 < lines.len() {
                if let Some((li_reg, imm_str)) = parse_two_op_insn(cur_trim, "li") {
                    if is_scratch_temp(li_reg) {
                        if let Some(imm) = parse_i64_imm(imm_str) {
                            let next_trim = lines[i + 1].trim();
                            if let Some((folded_line, folded_rd)) =
                                try_fold_li_alu_pair(li_reg, imm, next_trim)
                            {
                                if folded_rd == li_reg
                                    || is_scratch_dead_after(&lines, i + 2, li_reg)
                                {
                                    out.push(format!("    {folded_line}"));
                                    i += 2;
                                    continue;
                                }
                            }
                        }
                    }
                }
            }

            // 3b (-O3 RVA23 Zba). 折叠 `slli tmp, r_idx, 1|2|3` + `add rd, r_base, tmp` -> `sh{1|2|3}add rd, r_idx, r_base`
            if opt_level >= 3 && i + 1 < lines.len() {
                if let Some((slli_rd, r_idx, sh_str)) = parse_three_op_insn(cur_trim, "slli") {
                    if is_scratch_temp(slli_rd) {
                        if let Some(sh @ 1..=3) = parse_i64_imm(sh_str) {
                            let next_trim = lines[i + 1].trim();
                            if let Some((add_rd, rs1, rs2)) = parse_three_op_insn(next_trim, "add")
                            {
                                let base_opt = if rs2 == slli_rd && rs1 != slli_rd {
                                    Some(rs1)
                                } else if rs1 == slli_rd && rs2 != slli_rd {
                                    Some(rs2)
                                } else {
                                    None
                                };
                                if let Some(r_base) = base_opt {
                                    if add_rd == slli_rd
                                        || is_scratch_dead_after(&lines, i + 2, slli_rd)
                                    {
                                        out.push(format!("    sh{sh}add {add_rd}, {r_idx}, {r_base}"));
                                        i += 2;
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 4. 栈槽紧邻存后即取优化：`sd r1, off(s0)` 后紧跟 `ld r2, off(s0)`
            if opt_level >= 2 && i + 1 < lines.len() {
                if let Some((s_reg, s_mem)) = parse_two_op_insn(cur_trim, "sd") {
                    if s_mem.ends_with("(s0)") {
                        let next_trim = lines[i + 1].trim();
                        if let Some((l_reg, l_mem)) = parse_two_op_insn(next_trim, "ld") {
                            if s_mem == l_mem {
                                out.push(lines[i].clone());
                                if l_reg != s_reg {
                                    out.push(format!("    mv {l_reg}, {s_reg}"));
                                }
                                i += 2;
                                continue;
                            }
                        }
                    }
                }
            }

            // 5. 紧邻 ALU 临时结果搬运合并：`<alu> t0, a, b` + `mv a0, t0` -> `<alu> a0, a, b`（当后续不再读取 `t0` 时）
            if opt_level >= 2 && i + 1 < lines.len() {
                let next_trim = lines[i + 1].trim();
                if let Some((mv_dst, mv_src)) = parse_two_op_insn(next_trim, "mv") {
                    if mv_src == "t0"
                        && mv_dst == "a0"
                        && is_scratch_dead_after(&lines, i + 2, "t0")
                    {
                        if let Some(rewritten) = try_retarget_dest(cur_trim, "t0", "a0") {
                            out.push(format!("    {rewritten}"));
                            i += 2;
                            continue;
                        }
                    }
                }
            }

            // 6. 直落无条件跳转消除：`j .Lxxx` 后紧跟 `.Lxxx:`
            if let Some(target_lbl) = cur_trim.strip_prefix("j ") {
                let target_lbl = strip_asm_comment(target_lbl).trim();
                if i + 1 < lines.len() {
                    let next_trim = strip_asm_comment(lines[i + 1].trim()).trim();
                    if next_trim == format!("{target_lbl}:") {
                        i += 1;
                        continue;
                    }
                }
            }

            out.push(lines[i].clone());
            i += 1;
        }

        if out == lines {
            break;
        }
        lines = out;
    }

    let mut result = lines.join("\n");
    if asm.ends_with('\n') && !result.ends_with('\n') {
        result.push('\n');
    }
    result
}

fn strip_asm_comment(s: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            continue;
        }
        if ch == '#' && !in_quotes {
            return &s[..idx];
        }
    }
    s
}

fn is_scratch_temp(reg: &str) -> bool {
    matches!(reg, "t0" | "t1" | "t2" | "t3" | "t4" | "t5" | "t6")
}

fn parse_i64_imm(s: &str) -> Option<i64> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix("-0x").or_else(|| t.strip_prefix("-0X")) {
        u64::from_str_radix(hex, 16)
            .ok()
            .map(|v| (v as i64).wrapping_neg())
    } else if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok().map(|v| v as i64)
    } else {
        t.parse::<i64>().ok()
    }
}

fn parse_two_op_insn<'a>(line: &'a str, mnemonic: &str) -> Option<(&'a str, &'a str)> {
    let clean = strip_asm_comment(line).trim();
    let rest = clean.strip_prefix(mnemonic)?;
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let mut parts = rest.trim().split(',');
    let op1 = parts.next()?.trim();
    let op2 = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    Some((op1, op2))
}

fn parse_three_op_insn<'a>(line: &'a str, mnemonic: &str) -> Option<(&'a str, &'a str, &'a str)> {
    let clean = strip_asm_comment(line).trim();
    let rest = clean.strip_prefix(mnemonic)?;
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let mut parts = rest.trim().split(',');
    let op1 = parts.next()?.trim();
    let op2 = parts.next()?.trim();
    let op3 = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    Some((op1, op2, op3))
}

fn try_fold_li_alu_pair<'a>(
    li_reg: &str,
    imm: i64,
    next_line: &'a str,
) -> Option<(String, &'a str)> {
    let in_simm12 = (-2048..=2047).contains(&imm);

    if let Some((rd, rs1, rs2)) = parse_three_op_insn(next_line, "add") {
        if in_simm12 && rs2 == li_reg && rs1 != li_reg {
            return Some((format!("addi {rd}, {rs1}, {imm}"), rd));
        }
        if in_simm12 && rs1 == li_reg && rs2 != li_reg {
            return Some((format!("addi {rd}, {rs2}, {imm}"), rd));
        }
    }

    if let Some((rd, rs1, rs2)) = parse_three_op_insn(next_line, "sub") {
        let neg_imm = imm.checked_neg()?;
        if (-2048..=2047).contains(&neg_imm) && rs2 == li_reg && rs1 != li_reg {
            return Some((format!("addi {rd}, {rs1}, {neg_imm}"), rd));
        }
    }

    for (r_op, i_op) in [
        ("and", "andi"),
        ("or", "ori"),
        ("xor", "xori"),
        ("slt", "slti"),
        ("sltu", "sltiu"),
    ] {
        if let Some((rd, rs1, rs2)) = parse_three_op_insn(next_line, r_op) {
            if in_simm12 && rs2 == li_reg && rs1 != li_reg {
                return Some((format!("{i_op} {rd}, {rs1}, {imm}"), rd));
            }
        }
    }

    for (r_op, i_op) in [
        ("sll", "slli"),
        ("srl", "srli"),
        ("sra", "srai"),
        ("bset", "bseti"),
        ("bclr", "bclri"),
        ("binv", "binvi"),
        ("bext", "bexti"),
    ] {
        if let Some((rd, rs1, rs2)) = parse_three_op_insn(next_line, r_op) {
            if (0..=63).contains(&imm) && rs2 == li_reg && rs1 != li_reg {
                return Some((format!("{i_op} {rd}, {rs1}, {imm}"), rd));
            }
        }
    }

    None
}

/// 检查调用者保存临时寄存器 `reg` (`t0..t6`) 从 `start_idx` 起是否一定在被读取前即被覆写或离开当前函数。
fn is_scratch_dead_after(lines: &[String], start_idx: usize, reg: &str) -> bool {
    is_scratch_dead_from(lines, start_idx, reg, 0)
}

fn is_scratch_dead_from(lines: &[String], start_idx: usize, reg: &str, depth: u8) -> bool {
    if depth > 2 {
        return false;
    }

    for line in &lines[start_idx..] {
        let clean = strip_asm_comment(line).trim();
        if clean.is_empty() {
            continue;
        }
        if clean == ".data" || clean.starts_with(".section") || clean.starts_with(".globl ") {
            return true;
        }
        if clean.starts_with('.') && !clean.ends_with(':') {
            continue;
        }
        if clean.ends_with(':') {
            continue;
        }
        if clean == "ret" || clean == "ebreak" {
            return true;
        }

        let Some((mnem, rest)) = clean.split_once([' ', '\t']) else {
            // 无操作数内联指令（如 `wfi`, `sret`, `ecall`）不读取 `t0..t6`
            continue;
        };
        let ops: Vec<&str> = rest.split(',').map(str::trim).collect();

        match mnem {
            // 函数调用会破坏所有调用者保存临时寄存器 `t0..t6`，且不以 `t0..t6` 传参
            "jal" => return true,
            "j" => {
                let target = ops[0];
                if target.ends_with("_epilogue") {
                    return true;
                }
                return find_label_index(lines, target)
                    .is_some_and(|t_idx| is_scratch_dead_from(lines, t_idx + 1, reg, depth + 1));
            }
            "beq" | "bne" | "blt" | "bge" | "bltu" | "bgeu" => {
                if ops.first().copied() == Some(reg) || ops.get(1).copied() == Some(reg) {
                    return false;
                }
                if let Some(target) = ops.get(2).copied() {
                    let target_dead = find_label_index(lines, target).is_some_and(|t_idx| {
                        is_scratch_dead_from(lines, t_idx + 1, reg, depth + 1)
                    });
                    if !target_dead {
                        return false;
                    }
                }
            }
            "sb" | "sh" | "sw" | "sd" => {
                if ops.first().copied() == Some(reg)
                    || ops.get(1).and_then(|m| mem_base_reg(m)) == Some(reg)
                {
                    return false;
                }
            }
            "lb" | "lbu" | "lh" | "lhu" | "lw" | "lwu" | "ld" => {
                if ops.get(1).and_then(|m| mem_base_reg(m)) == Some(reg) {
                    return false;
                }
                if ops.first().copied() == Some(reg) {
                    return true;
                }
            }
            "li" | "la" => {
                if ops.first().copied() == Some(reg) {
                    return true;
                }
            }
            "mv" => {
                if ops.get(1).copied() == Some(reg) {
                    return false;
                }
                if ops.first().copied() == Some(reg) {
                    return true;
                }
            }
            "csrrw" | "csrrs" | "csrrc" => {
                if ops.get(2).copied() == Some(reg) {
                    return false;
                }
                if ops.first().copied() == Some(reg) {
                    return true;
                }
            }
            "clz" | "ctz" | "cpop" | "rev8" | "orc.b" => {
                if ops.get(1).copied() == Some(reg) {
                    return false;
                }
                if ops.first().copied() == Some(reg) {
                    return true;
                }
            }
            "addi" | "addiw" | "add" | "sub" | "mul" | "div" | "divu" | "rem" | "remu" | "and"
            | "andi" | "or" | "ori" | "xor" | "xori" | "sll" | "slli" | "srl" | "srli" | "sra"
            | "srai" | "slt" | "slti" | "sltu" | "sltiu" | "sh1add" | "sh2add" | "sh3add"
            | "czero.eqz" | "czero.nez" | "min" | "minu" | "max" | "maxu" | "bset" | "bseti"
            | "bclr" | "bclri" | "binv" | "binvi" | "bext" | "bexti" => {
                if ops.iter().skip(1).any(|&r| r == reg) {
                    return false;
                }
                if ops.first().copied() == Some(reg) {
                    return true;
                }
            }
            _ => {
                // 对未知内联汇编指令保守处理：若提及该寄存器名则视为存活
                if ops.iter().any(|op| op.contains(reg)) {
                    return false;
                }
            }
        }
    }

    true
}

fn mem_base_reg(mem_op: &str) -> Option<&str> {
    let open = mem_op.find('(')?;
    let close = mem_op.find(')')?;
    if open < close {
        Some(mem_op[open + 1..close].trim())
    } else {
        None
    }
}

fn find_label_index(lines: &[String], label: &str) -> Option<usize> {
    let target = format!("{label}:");
    lines
        .iter()
        .position(|l| strip_asm_comment(l).trim() == target)
}

fn try_retarget_dest(line: &str, old_rd: &str, new_rd: &str) -> Option<String> {
    let clean = strip_asm_comment(line).trim();
    for mnem in [
        "addi", "add", "sub", "mul", "div", "divu", "rem", "remu", "and", "andi", "or", "ori",
        "xor", "xori", "sll", "slli", "srl", "srli", "sra", "srai", "slt", "slti", "sltu",
        "sltiu", "sh1add", "sh2add", "sh3add", "czero.eqz", "czero.nez", "min", "minu", "max",
        "maxu", "clz", "ctz", "cpop", "rev8", "orc.b", "bset", "bseti", "bclr", "bclri", "binv",
        "binvi", "bext", "bexti", "li", "la", "ld", "lw", "lwu", "lb", "lbu", "lh", "lhu",
    ] {
        if let Some(rest) = clean.strip_prefix(mnem) {
            if rest.starts_with(' ') || rest.starts_with('\t') {
                let mut parts = rest.trim().splitn(2, ',');
                let rd = parts.next()?.trim();
                let tail = parts.next()?.trim();
                if rd == old_rd {
                    return Some(format!("{mnem} {new_rd}, {tail}"));
                }
            }
        }
    }
    None
}
