//! Phase 2b: SysC 语义与静态类型检查器 / Semantic & Static Type Checker (`sema.rs`)
//!
//! 对语法树执行两遍语义验证与类型推导（并将推导后的精确 `SysType` 回填至每个 `Expr.ty` 节点）：
//! 1. **结构体自然对齐内存布局计算**：计算每个字段的字节偏移（`offset`）、对齐边界（`align`）与总大小（`size`），拒绝非法递归值嵌套与重复字段。
//! 2. **作用域符号解析**：维护全局作用域与词法嵌套块作用域（支持局部变量遮蔽外层同名变量）。
//! 3. **指针算术自动缩放规则（Pointer Scaling Rules）**：
//!    - `ptr + k` / `k + ptr` / `ptr - k` / `ptr += k` / `ptr -= k`：偏移量按 `sizeof(*ptr)` 字节自动缩放（例如 `int*` 步长为 4B，`u64*` 步长为 8B，`u8*`/`char*`/`void*` 步长为 1B，`struct S*` 步长为 `sizeof(struct S)`）。
//!    - `ptr1 - ptr2`：同类型指针相减返回元素个数差 `(addr1 - addr2) / sizeof(*ptr1)`（类型为 `i64`）。
//!    - `arr[i]` / `ptr[i]`：等价于 `*(ptr + i)`，按元素字节步长寻址。
//! 4. **OS 裸机内建原语校验**：校验 `mmio_*`、`csr_*`（12-bit CSR 地址范围 `0x000..=0xFFF` 或标准 CSR 名称）、`ecall`、`asm("...")` 参数合法性。
//! 5. **控制流合法性校验**：检查循环外非法 `break`/`continue`、函数返回值类型兼容性等。

use std::collections::{HashMap, HashSet};

use crate::ast::{
    BinOp, ConstDecl, Expr, ExprKind, FuncDecl, GlobalInit, IntrinsicKind, Program, Stmt,
    StructDef, SysType, UnaryOp, VarInit,
};
use crate::lexer::Span;
use crate::{CompileError, ErrorStage};

/// 结构体单个字段的内存布局描述 / Resolved byte layout of a single struct field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldLayout {
    pub name: String,
    pub ty: SysType,
    /// 字段相对于结构体起始地址的字节偏移 / Byte offset from struct base
    pub offset: usize,
    pub size: usize,
    pub align: usize,
}

/// 结构体完整内存布局描述 / Complete natural-alignment memory layout of a struct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructLayout {
    pub name: String,
    pub size: usize,
    pub align: usize,
    pub fields: Vec<FieldLayout>,
}

impl StructLayout {
    /// 查找字段信息 / Lookup a field by name.
    pub fn find_field(&self, name: &str) -> Option<&FieldLayout> {
        self.fields.iter().find(|f| f.name == name)
    }
}

/// 函数签名元数据 / Resolved function signature metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuncSig {
    pub name: String,
    pub params: Vec<SysType>,
    pub ret_ty: SysType,
    pub span: Span,
}

/// 全局变量编译期解析后的数据表示 / Resolved global variable metadata and constant initializer values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedGlobal {
    pub name: String,
    pub ty: SysType,
    pub size: usize,
    pub align: usize,
    /// 标量常量初值、字符串字面量初值或数组初值列表
    pub init: ResolvedGlobalInit,
}

/// 全局变量初值类别 / Resolved global initializer payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedGlobalInit {
    /// 未显式初始化（清零）
    Zeroed,
    /// 整数标量常量
    Scalar(i64),
    /// 字符串字面量指针（`char* s = "hello";`）
    StringPtr(String),
    /// 一维数组常量列表
    Array(Vec<i64>),
}

/// 语义检查阶段汇总出的全局类型与符号上下文 / Complete semantic analysis output context.
#[derive(Debug, Clone)]
pub struct SemanticInfo {
    pub consts: HashMap<String, i64>,
    pub structs: HashMap<String, StructLayout>,
    pub globals: HashMap<String, SysType>,
    pub ordered_globals: Vec<ResolvedGlobal>,
    pub functions: HashMap<String, FuncSig>,
}

/// 兼容历史命名别名 / Public type alias for semantic context.
pub type SemanticContext = SemanticInfo;

impl SemanticInfo {
    /// 计算任意 `SysType` 在 RV64 LP64 下的字节大小 / Compute `sizeof(ty)` in bytes.
    pub fn size_of(&self, ty: &SysType) -> Result<usize, String> {
        match ty {
            SysType::Void => Ok(0),
            SysType::I8 | SysType::U8 => Ok(1),
            SysType::I16 | SysType::U16 => Ok(2),
            SysType::I32 | SysType::U32 => Ok(4),
            SysType::I64 | SysType::U64 | SysType::Ptr(_) => Ok(8),
            SysType::Array(elem, len) => Ok(self.size_of(elem)? * len),
            SysType::Struct(name) => self
                .structs
                .get(name)
                .map(|s| s.size)
                .ok_or_else(|| format!("unknown struct `struct {name}`")),
        }
    }

    /// 计算任意 `SysType` 的自然对齐字节数 / Compute `alignof(ty)` in bytes.
    pub fn align_of(&self, ty: &SysType) -> Result<usize, String> {
        match ty {
            SysType::Void | SysType::I8 | SysType::U8 => Ok(1),
            SysType::I16 | SysType::U16 => Ok(2),
            SysType::I32 | SysType::U32 => Ok(4),
            SysType::I64 | SysType::U64 | SysType::Ptr(_) => Ok(8),
            SysType::Array(elem, _) => self.align_of(elem),
            SysType::Struct(name) => self
                .structs
                .get(name)
                .map(|s| s.align)
                .ok_or_else(|| format!("unknown struct `struct {name}`")),
        }
    }

    /// 计算指针算术或数组下标的元素字节步长（`void*` 步长为 1 字节）/ Element stride for pointer scaling.
    pub fn elem_stride(&self, pointee: &SysType) -> Result<usize, String> {
        if *pointee == SysType::Void {
            return Ok(1);
        }
        let sz = self.size_of(pointee)?;
        Ok(sz.max(1))
    }
}

const fn align_up(val: usize, align: usize) -> usize {
    if align <= 1 {
        val
    } else {
        (val + align - 1) & !(align - 1)
    }
}

/// 标准 RISC-V CSR 名称解析（供 `csr_read("mstatus")` 等符号式调用使用）
pub fn lookup_csr_by_name(name: &str) -> Option<u16> {
    let lower = name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "sstatus" => Some(0x100),
        "sie" => Some(0x104),
        "stvec" => Some(0x105),
        "scounteren" => Some(0x106),
        "senvcfg" => Some(0x10A),
        "sscratch" => Some(0x140),
        "sepc" => Some(0x141),
        "scause" => Some(0x142),
        "stval" => Some(0x143),
        "sip" => Some(0x144),
        "satp" => Some(0x180),
        "mstatus" => Some(0x300),
        "misa" => Some(0x301),
        "medeleg" => Some(0x302),
        "mideleg" => Some(0x303),
        "mie" => Some(0x304),
        "mtvec" => Some(0x305),
        "mcounteren" => Some(0x306),
        "menvcfg" => Some(0x30A),
        "mscratch" => Some(0x340),
        "mepc" => Some(0x341),
        "mcause" => Some(0x342),
        "mtval" => Some(0x343),
        "mip" => Some(0x344),
        "pmpcfg0" => Some(0x3A0),
        "pmpaddr0" => Some(0x3B0),
        "mcycle" => Some(0xB00),
        "minstret" => Some(0xB02),
        "cycle" => Some(0xC00),
        "time" => Some(0xC01),
        "instret" => Some(0xC02),
        "mvendorid" => Some(0xF11),
        "marchid" => Some(0xF12),
        "mimpid" => Some(0xF13),
        "mhartid" => Some(0xF14),
        _ => None,
    }
}

#[derive(Clone)]
enum ScopeEntry {
    Var(SysType),
    Const(i64),
}

struct TypeChecker {
    info: SemanticInfo,
    scopes: Vec<HashMap<String, ScopeEntry>>,
    current_ret_ty: SysType,
    loop_depth: usize,
}

impl TypeChecker {
    fn new() -> Self {
        Self {
            info: SemanticInfo {
                consts: HashMap::new(),
                structs: HashMap::new(),
                globals: HashMap::new(),
                ordered_globals: Vec::new(),
                functions: HashMap::new(),
            },
            scopes: Vec::new(),
            current_ret_ty: SysType::Void,
            loop_depth: 0,
        }
    }

    fn err(&self, span: Span, msg: impl Into<String>) -> CompileError {
        CompileError {
            stage: ErrorStage::Semantic,
            line: span.line,
            col: span.col,
            message: msg.into(),
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn define_local(
        &mut self,
        name: String,
        entry: ScopeEntry,
        span: Span,
    ) -> Result<(), CompileError> {
        let cur = self.scopes.last_mut().expect("active local scope");
        if cur.contains_key(&name) {
            return Err(self.err(
                span,
                format!("duplicate local declaration of `{name}` in the same scope"),
            ));
        }
        cur.insert(name, entry);
        Ok(())
    }

    fn lookup_symbol(&self, name: &str) -> Option<ScopeEntry> {
        for scope in self.scopes.iter().rev() {
            if let Some(entry) = scope.get(name) {
                return Some(entry.clone());
            }
        }
        if let Some(&val) = self.info.consts.get(name) {
            return Some(ScopeEntry::Const(val));
        }
        if let Some(ty) = self.info.globals.get(name) {
            return Some(ScopeEntry::Var(ty.clone()));
        }
        None
    }

    fn validate_type_exists(&self, ty: &SysType, span: Span) -> Result<(), CompileError> {
        match ty {
            SysType::Struct(name) => {
                if !self.info.structs.contains_key(name) {
                    return Err(self.err(span, format!("undefined struct `struct {name}`")));
                }
                Ok(())
            }
            SysType::Ptr(inner) => {
                // 允许指向已声明结构体（包括自引用结构体指针）
                if let SysType::Struct(name) = inner.as_ref() {
                    if !self.info.structs.contains_key(name) {
                        return Err(self.err(span, format!("undefined struct `struct {name}`")));
                    }
                    Ok(())
                } else {
                    self.validate_type_exists(inner, span)
                }
            }
            SysType::Array(elem, _) => {
                if *elem.as_ref() == SysType::Void {
                    return Err(self.err(span, "array of `void` is not allowed"));
                }
                self.validate_type_exists(elem, span)
            }
            _ => Ok(()),
        }
    }

    // ========================================================================
    // Pass 1: 常量、结构体布局、全局变量与函数签名注册
    // ========================================================================

    fn compute_all_structs(&mut self, defs: &[StructDef]) -> Result<(), CompileError> {
        let mut raw_map: HashMap<String, &StructDef> = HashMap::new();
        for def in defs {
            if raw_map.contains_key(&def.name) {
                return Err(self.err(
                    def.span,
                    format!("redefinition of `struct {}`", def.name),
                ));
            }
            raw_map.insert(def.name.clone(), def);
        }

        let mut visiting = HashSet::new();
        for def in defs {
            self.resolve_struct_layout(&def.name, &raw_map, &mut visiting)?;
        }
        Ok(())
    }

    fn resolve_struct_layout(
        &mut self,
        name: &str,
        raw_map: &HashMap<String, &StructDef>,
        visiting: &mut HashSet<String>,
    ) -> Result<StructLayout, CompileError> {
        if let Some(existing) = self.info.structs.get(name) {
            return Ok(existing.clone());
        }
        let Some(&def) = raw_map.get(name) else {
            return Err(CompileError {
                stage: ErrorStage::Semantic,
                line: 1,
                col: 1,
                message: format!("undefined struct `struct {name}`"),
            });
        };

        if !visiting.insert(name.to_string()) {
            return Err(self.err(
                def.span,
                format!("recursive value cycle in `struct {name}`; use a pointer `struct {name}*` instead"),
            ));
        }

        let mut seen_fields = HashSet::new();
        let mut fields = Vec::new();
        let mut offset = 0usize;
        let mut max_align = 1usize;

        for f in &def.fields {
            if !seen_fields.insert(f.name.clone()) {
                return Err(self.err(
                    f.span,
                    format!("duplicate field `{}` in `struct {}`", f.name, def.name),
                ));
            }
            let (f_size, f_align) = self.resolve_field_type_metrics(&f.ty, f.span, raw_map, visiting)?;
            offset = align_up(offset, f_align);
            fields.push(FieldLayout {
                name: f.name.clone(),
                ty: f.ty.clone(),
                offset,
                size: f_size,
                align: f_align,
            });
            offset += f_size;
            if f_align > max_align {
                max_align = f_align;
            }
        }

        visiting.remove(name);
        let total_size = align_up(offset, max_align).max(1);
        let layout = StructLayout {
            name: def.name.clone(),
            size: total_size,
            align: max_align,
            fields,
        };
        self.info.structs.insert(def.name.clone(), layout.clone());
        Ok(layout)
    }

    fn resolve_field_type_metrics(
        &mut self,
        ty: &SysType,
        span: Span,
        raw_map: &HashMap<String, &StructDef>,
        visiting: &mut HashSet<String>,
    ) -> Result<(usize, usize), CompileError> {
        match ty {
            SysType::Void => Err(self.err(span, "struct field cannot have type `void`")),
            SysType::I8 | SysType::U8 => Ok((1, 1)),
            SysType::I16 | SysType::U16 => Ok((2, 2)),
            SysType::I32 | SysType::U32 => Ok((4, 4)),
            SysType::I64 | SysType::U64 => Ok((8, 8)),
            SysType::Ptr(inner) => {
                // 校验指针目标如果是 struct，必须存在于 raw_map 中
                if let SysType::Struct(sname) = inner.as_ref() {
                    if !raw_map.contains_key(sname.as_str())
                        && !self.info.structs.contains_key(sname)
                    {
                        return Err(self.err(
                            span,
                            format!("pointer to undefined struct `struct {sname}`"),
                        ));
                    }
                }
                Ok((8, 8))
            }
            SysType::Array(elem, len) => {
                let (es, ea) = self.resolve_field_type_metrics(elem, span, raw_map, visiting)?;
                Ok((es * len, ea))
            }
            SysType::Struct(sname) => {
                if !raw_map.contains_key(sname.as_str()) && !self.info.structs.contains_key(sname) {
                    return Err(self.err(span, format!("undefined struct `struct {sname}`")));
                }
                let sub = self.resolve_struct_layout(sname, raw_map, visiting)?;
                Ok((sub.size, sub.align))
            }
        }
    }

    fn eval_sema_const(&self, expr: &Expr) -> Result<i64, CompileError> {
        Ok(self.eval_sema_const_typed(expr)?.0)
    }

    fn eval_sema_const_typed(&self, expr: &Expr) -> Result<(i64, bool), CompileError> {
        match &expr.kind {
            ExprKind::IntLit(v) => Ok((*v as i64, *v > i64::MAX as u64)),
            ExprKind::CharLit(c) => Ok((*c as i64, true)),
            ExprKind::Ident(name) => {
                if let Some(ScopeEntry::Const(v)) = self.lookup_symbol(name) {
                    Ok((v, false))
                } else {
                    Err(self.err(
                        expr.span,
                        format!("`{name}` is not a compile-time constant"),
                    ))
                }
            }
            ExprKind::SizeofType(ty) => self
                .info
                .size_of(ty)
                .map(|n| (n as i64, true))
                .map_err(|m| self.err(expr.span, m)),
            ExprKind::Cast { target_ty, expr: inner } => {
                let (v, _) = self.eval_sema_const_typed(inner)?;
                Ok(match target_ty {
                    SysType::U8 => ((v as u8) as i64, true),
                    SysType::I8 => ((v as i8) as i64, false),
                    SysType::U16 => ((v as u16) as i64, true),
                    SysType::I16 => ((v as i16) as i64, false),
                    SysType::U32 => ((v as u32) as i64, true),
                    SysType::I32 => ((v as i32) as i64, false),
                    SysType::U64 | SysType::Ptr(_) => (v, true),
                    _ => (v, false),
                })
            }
            ExprKind::Unary { op, expr: inner } => {
                let (v, u) = self.eval_sema_const_typed(inner)?;
                match op {
                    UnaryOp::Neg => Ok((v.wrapping_neg(), u)),
                    UnaryOp::Plus => Ok((v, u)),
                    UnaryOp::BitNot => Ok((!v, u)),
                    UnaryOp::LogNot => Ok((i64::from(v == 0), false)),
                    _ => Err(self.err(expr.span, "invalid unary operator in constant expression")),
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                if *op == BinOp::LogAnd {
                    let (l, _) = self.eval_sema_const_typed(lhs)?;
                    if l == 0 {
                        return Ok((0, false));
                    }
                    let (r, _) = self.eval_sema_const_typed(rhs)?;
                    return Ok((i64::from(r != 0), false));
                }
                if *op == BinOp::LogOr {
                    let (l, _) = self.eval_sema_const_typed(lhs)?;
                    if l != 0 {
                        return Ok((1, false));
                    }
                    let (r, _) = self.eval_sema_const_typed(rhs)?;
                    return Ok((i64::from(r != 0), false));
                }
                let (l, lu) = self.eval_sema_const_typed(lhs)?;
                let (r, ru) = self.eval_sema_const_typed(rhs)?;
                let unsigned_pair = lu || ru;
                let sh = (r & 63) as u32;
                match op {
                    BinOp::Add => Ok((l.wrapping_add(r), unsigned_pair)),
                    BinOp::Sub => Ok((l.wrapping_sub(r), unsigned_pair)),
                    BinOp::Mul => Ok((l.wrapping_mul(r), unsigned_pair)),
                    BinOp::Div => {
                        if r == 0 {
                            return Err(self.err(expr.span, "division by zero in constant expression"));
                        }
                        if unsigned_pair {
                            Ok(((l as u64).wrapping_div(r as u64) as i64, true))
                        } else {
                            Ok((l.wrapping_div(r), false))
                        }
                    }
                    BinOp::Rem => {
                        if r == 0 {
                            return Err(self.err(expr.span, "modulo by zero in constant expression"));
                        }
                        if unsigned_pair {
                            Ok(((l as u64).wrapping_rem(r as u64) as i64, true))
                        } else {
                            Ok((l.wrapping_rem(r), false))
                        }
                    }
                    BinOp::BitAnd => Ok((l & r, unsigned_pair)),
                    BinOp::BitOr => Ok((l | r, unsigned_pair)),
                    BinOp::BitXor => Ok((l ^ r, unsigned_pair)),
                    BinOp::Shl => Ok((l.wrapping_shl(sh), lu)),
                    BinOp::Shr => {
                        if lu {
                            Ok((((l as u64).wrapping_shr(sh)) as i64, true))
                        } else {
                            Ok((l.wrapping_shr(sh), false))
                        }
                    }
                    BinOp::Eq => Ok((i64::from(l == r), false)),
                    BinOp::Ne => Ok((i64::from(l != r), false)),
                    BinOp::Lt => Ok((
                        i64::from(if unsigned_pair { (l as u64) < (r as u64) } else { l < r }),
                        false,
                    )),
                    BinOp::Le => Ok((
                        i64::from(if unsigned_pair { (l as u64) <= (r as u64) } else { l <= r }),
                        false,
                    )),
                    BinOp::Gt => Ok((
                        i64::from(if unsigned_pair { (l as u64) > (r as u64) } else { l > r }),
                        false,
                    )),
                    BinOp::Ge => Ok((
                        i64::from(if unsigned_pair { (l as u64) >= (r as u64) } else { l >= r }),
                        false,
                    )),
                    BinOp::LogAnd | BinOp::LogOr => unreachable!("handled above"),
                }
            }
            ExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                let (c, _) = self.eval_sema_const_typed(cond)?;
                if c != 0 {
                    self.eval_sema_const_typed(then_expr)
                } else {
                    self.eval_sema_const_typed(else_expr)
                }
            }
            _ => Err(self.err(expr.span, "expected compile-time constant expression")),
        }
    }

    fn register_consts(&mut self, consts: &mut [ConstDecl]) -> Result<(), CompileError> {
        for c in consts {
            if self.info.consts.contains_key(&c.name) {
                return Err(self.err(c.span, format!("redefinition of constant `{}`", c.name)));
            }
            let val = self.eval_sema_const(&c.expr)?;
            c.value = val;
            self.info.consts.insert(c.name.clone(), val);
        }
        Ok(())
    }

    fn register_globals(&mut self, program: &mut Program) -> Result<(), CompileError> {
        for g in &mut program.globals {
            if g.ty == SysType::Void {
                return Err(self.err(g.span, format!("global variable `{}` cannot have type `void`", g.name)));
            }
            self.validate_type_exists(&g.ty, g.span)?;
            if self.info.globals.contains_key(&g.name) || self.info.consts.contains_key(&g.name) {
                return Err(self.err(g.span, format!("redefinition of global symbol `{}`", g.name)));
            }

            let size = self.info.size_of(&g.ty).map_err(|m| self.err(g.span, m))?;
            let align = self.info.align_of(&g.ty).map_err(|m| self.err(g.span, m))?;

            let resolved_init = match &mut g.init {
                None => ResolvedGlobalInit::Zeroed,
                Some(GlobalInit::Scalar(expr)) => {
                    if let ExprKind::StrLit(s) = &expr.kind {
                        if !matches!(g.ty, SysType::Ptr(_)) {
                            return Err(self.err(
                                expr.span,
                                "string literal initializer requires a pointer global (`char*` / `u8*`)",
                            ));
                        }
                        expr.ty = SysType::Ptr(Box::new(SysType::U8));
                        ResolvedGlobalInit::StringPtr(s.clone())
                    } else {
                        let val = self.eval_sema_const(expr)?;
                        expr.ty = g.ty.clone();
                        ResolvedGlobalInit::Scalar(val)
                    }
                }
                Some(GlobalInit::ArrayList(items)) => {
                    let SysType::Array(elem_ty, len) = &g.ty else {
                        return Err(self.err(g.span, "initializer list `{ ... }` is only valid for arrays"));
                    };
                    if items.len() > *len {
                        return Err(self.err(
                            g.span,
                            format!(
                                "too many initializer elements for `{}` (expected at most {}, got {})",
                                g.name,
                                len,
                                items.len()
                            ),
                        ));
                    }
                    let mut vals = Vec::with_capacity(*len);
                    for item in items {
                        let v = self.eval_sema_const(item)?;
                        item.ty = (**elem_ty).clone();
                        vals.push(v);
                    }
                    while vals.len() < *len {
                        vals.push(0);
                    }
                    ResolvedGlobalInit::Array(vals)
                }
            };

            self.info.globals.insert(g.name.clone(), g.ty.clone());
            self.info.ordered_globals.push(ResolvedGlobal {
                name: g.name.clone(),
                ty: g.ty.clone(),
                size,
                align,
                init: resolved_init,
            });
        }
        Ok(())
    }

    fn register_functions(&mut self, funcs: &[FuncDecl]) -> Result<(), CompileError> {
        let mut defined = HashSet::new();
        for f in funcs {
            if IntrinsicKind::from_name(&f.name).is_some() {
                return Err(self.err(
                    f.span,
                    format!("function `{}` conflicts with built-in OS intrinsic", f.name),
                ));
            }
            self.validate_type_exists(&f.ret_ty, f.span)?;
            if matches!(f.ret_ty, SysType::Array(_, _) | SysType::Struct(_)) {
                return Err(self.err(
                    f.span,
                    format!("function `{}` cannot return aggregate `{}` by value; return a pointer instead", f.name, f.ret_ty),
                ));
            }

            let mut param_types = Vec::with_capacity(f.params.len());
            let mut param_names = HashSet::new();
            for p in &f.params {
                if p.ty == SysType::Void {
                    return Err(self.err(p.span, format!("parameter `{}` cannot have type `void`", p.name)));
                }
                self.validate_type_exists(&p.ty, p.span)?;
                if !param_names.insert(&p.name) {
                    return Err(self.err(p.span, format!("duplicate parameter `{}` in `{}`", p.name, f.name)));
                }
                // 数组形参退化为指针
                param_types.push(p.ty.decay());
            }

            if !f.is_prototype && !defined.insert(f.name.clone()) {
                return Err(self.err(f.span, format!("redefinition of function `{}`", f.name)));
            }

            if let Some(prev) = self.info.functions.get(&f.name) {
                if prev.params != param_types || prev.ret_ty != f.ret_ty {
                    return Err(self.err(
                        f.span,
                        format!("conflicting signature for function `{}`", f.name),
                    ));
                }
            } else {
                self.info.functions.insert(
                    f.name.clone(),
                    FuncSig {
                        name: f.name.clone(),
                        params: param_types,
                        ret_ty: f.ret_ty.clone(),
                        span: f.span,
                    },
                );
            }
        }
        Ok(())
    }

    // ========================================================================
    // Pass 2: 函数体与表达式语义检查 + 类型回填
    // ========================================================================

    fn check_function(&mut self, func: &mut FuncDecl) -> Result<(), CompileError> {
        if func.is_prototype {
            return Ok(());
        }

        self.current_ret_ty = func.ret_ty.clone();
        self.loop_depth = 0;
        self.scopes.clear();
        self.push_scope();

        for p in &mut func.params {
            p.ty = p.ty.decay();
            self.define_local(p.name.clone(), ScopeEntry::Var(p.ty.clone()), p.span)?;
        }

        for stmt in &mut func.body {
            self.check_stmt(stmt)?;
        }

        self.pop_scope();
        Ok(())
    }

    fn check_stmt(&mut self, stmt: &mut Stmt) -> Result<(), CompileError> {
        match stmt {
            Stmt::Block(stmts, _) => {
                self.push_scope();
                for s in stmts {
                    self.check_stmt(s)?;
                }
                self.pop_scope();
                Ok(())
            }
            Stmt::Empty(_) => Ok(()),
            Stmt::ConstDecl(c) => {
                let val = self.eval_sema_const(&c.expr)?;
                c.value = val;
                self.define_local(c.name.clone(), ScopeEntry::Const(val), c.span)
            }
            Stmt::VarDecl(decls, _) => {
                for d in decls {
                    if d.ty == SysType::Void {
                        return Err(self.err(
                            d.span,
                            format!("variable `{}` cannot have type `void`", d.name),
                        ));
                    }
                    self.validate_type_exists(&d.ty, d.span)?;

                    if let Some(init) = &mut d.init {
                        match init {
                            VarInit::Scalar(expr) => {
                                let rhs_ty = self.check_expr(expr)?;
                                self.check_assign_compatible(&d.ty, &rhs_ty, &expr.kind, expr.span)?;
                            }
                            VarInit::ArrayList(items) => {
                                let SysType::Array(elem_ty, len) = &d.ty else {
                                    return Err(self.err(
                                        d.span,
                                        "array initializer `{ ... }` requires an array variable",
                                    ));
                                };
                                if items.len() > *len {
                                    return Err(self.err(
                                        d.span,
                                        format!(
                                            "excess elements in array initializer for `{}` (max {}, got {})",
                                            d.name,
                                            len,
                                            items.len()
                                        ),
                                    ));
                                }
                                for item in items {
                                    let it_ty = self.check_expr(item)?;
                                    self.check_assign_compatible(elem_ty, &it_ty, &item.kind, item.span)?;
                                }
                            }
                        }
                    }

                    self.define_local(d.name.clone(), ScopeEntry::Var(d.ty.clone()), d.span)?;
                }
                Ok(())
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                let cond_ty = self.check_expr(cond)?;
                if !cond_ty.is_scalar() {
                    return Err(self.err(
                        cond.span,
                        format!("`if` condition must be scalar, found `{cond_ty}`"),
                    ));
                }
                self.check_stmt(then_branch)?;
                if let Some(eb) = else_branch {
                    self.check_stmt(eb)?;
                }
                Ok(())
            }
            Stmt::While { cond, body, .. } => {
                let cond_ty = self.check_expr(cond)?;
                if !cond_ty.is_scalar() {
                    return Err(self.err(
                        cond.span,
                        format!("`while` condition must be scalar, found `{cond_ty}`"),
                    ));
                }
                self.loop_depth += 1;
                let res = self.check_stmt(body);
                self.loop_depth -= 1;
                res
            }
            Stmt::For {
                init,
                cond,
                step,
                body,
                ..
            } => {
                self.push_scope();
                if let Some(init_stmt) = init {
                    self.check_stmt(init_stmt)?;
                }
                if let Some(c) = cond {
                    let c_ty = self.check_expr(c)?;
                    if !c_ty.is_scalar() {
                        self.pop_scope();
                        return Err(self.err(
                            c.span,
                            format!("`for` condition must be scalar, found `{c_ty}`"),
                        ));
                    }
                }
                if let Some(s) = step {
                    self.check_expr(s)?;
                }
                self.loop_depth += 1;
                let res = self.check_stmt(body);
                self.loop_depth -= 1;
                self.pop_scope();
                res
            }
            Stmt::Break(sp) => {
                if self.loop_depth == 0 {
                    return Err(self.err(*sp, "`break` statement not within a loop"));
                }
                Ok(())
            }
            Stmt::Continue(sp) => {
                if self.loop_depth == 0 {
                    return Err(self.err(*sp, "`continue` statement not within a loop"));
                }
                Ok(())
            }
            Stmt::Return(opt_expr, sp) => match (opt_expr, &self.current_ret_ty.clone()) {
                (None, SysType::Void) => Ok(()),
                (None, expected) => Err(self.err(
                    *sp,
                    format!("non-void function must return a value of type `{expected}`"),
                )),
                (Some(e), SysType::Void) => Err(self.err(
                    e.span,
                    "cannot return a value from a `void` function",
                )),
                (Some(e), expected) => {
                    let actual = self.check_expr(e)?;
                    self.check_assign_compatible(expected, &actual, &e.kind, e.span)
                }
            },
            Stmt::Expr(e) => {
                self.check_expr(e)?;
                Ok(())
            }
        }
    }

    fn is_addressable_lvalue(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Ident(name) => matches!(self.lookup_symbol(name), Some(ScopeEntry::Var(_))),
            ExprKind::Unary {
                op: UnaryOp::Deref, ..
            }
            | ExprKind::Index { .. }
            | ExprKind::Field { .. }
            | ExprKind::PtrField { .. } => true,
            _ => false,
        }
    }

    fn is_assignable_lvalue(&self, expr: &Expr) -> bool {
        if !self.is_addressable_lvalue(expr) {
            return false;
        }
        // 数组整体不可直接被赋值
        !matches!(expr.ty, SysType::Array(_, _))
    }

    fn check_assign_compatible(
        &self,
        lhs: &SysType,
        rhs: &SysType,
        rhs_kind: &ExprKind,
        span: Span,
    ) -> Result<(), CompileError> {
        let rhs_decayed = rhs.decay();
        if lhs == &rhs_decayed {
            return Ok(());
        }
        // 整数类型之间允许隐式拓宽或截断转换（C 标准系统编程语义）
        if lhs.is_integer() && rhs_decayed.is_integer() {
            return Ok(());
        }
        // 指针兼容性：`0` 空指针常量、`void*` 与任意 `T*` 互转、整数地址赋给指针（支持系统编程直接地址或显式转换）
        if let SysType::Ptr(l_inner) = lhs {
            if matches!(rhs_kind, ExprKind::IntLit(0)) {
                return Ok(());
            }
            if let SysType::Ptr(r_inner) = &rhs_decayed {
                if **l_inner == SysType::Void
                    || **r_inner == SysType::Void
                    || l_inner == r_inner
                {
                    return Ok(());
                }
                // `char*` 与 `u8*` 在 AST 中均为 `Ptr(U8)`，天然相等；不同类型指针未显式强转时报错
                return Err(self.err(
                    span,
                    format!(
                        "incompatible pointer types: expected `{lhs}`, found `{rhs_decayed}` (use an explicit cast `({lhs})...`)"
                    ),
                ));
            }
        }
        Err(self.err(
            span,
            format!("type mismatch: cannot convert `{rhs_decayed}` to `{lhs}`"),
        ))
    }

    fn common_int_type(a: &SysType, b: &SysType) -> SysType {
        let ra = a.int_rank().max(4);
        let rb = b.int_rank().max(4);
        let rank = ra.max(rb);
        if rank >= 8 {
            if a == &SysType::U64 || b == &SysType::U64 {
                SysType::U64
            } else {
                SysType::I64
            }
        } else if a == &SysType::U32 || b == &SysType::U32 {
            SysType::U32
        } else {
            SysType::I32
        }
    }

    fn check_expr(&mut self, expr: &mut Expr) -> Result<SysType, CompileError> {
        let sp = expr.span;
        let resolved_ty = match &mut expr.kind {
            ExprKind::IntLit(v) => {
                if *v <= i32::MAX as u64 {
                    SysType::I32
                } else if *v <= i64::MAX as u64 {
                    SysType::I64
                } else {
                    SysType::U64
                }
            }
            ExprKind::CharLit(_) => SysType::U8,
            ExprKind::StrLit(_) => SysType::Ptr(Box::new(SysType::U8)),
            ExprKind::Ident(name) => match self.lookup_symbol(name) {
                Some(ScopeEntry::Var(ty)) => ty,
                Some(ScopeEntry::Const(_)) => SysType::I64,
                None => {
                    return Err(self.err(sp, format!("undeclared identifier `{name}`")));
                }
            },
            ExprKind::SizeofType(ty) => {
                self.validate_type_exists(ty, sp)?;
                SysType::U64
            }
            ExprKind::SizeofExpr(inner) => {
                self.check_expr(inner)?;
                SysType::U64
            }
            ExprKind::Cast { target_ty, expr: inner } => {
                self.validate_type_exists(target_ty, sp)?;
                let inner_ty = self.check_expr(inner)?.decay();
                if *target_ty != SysType::Void && (!target_ty.is_scalar() || !inner_ty.is_scalar()) {
                    return Err(self.err(
                        sp,
                        format!("invalid cast from `{inner_ty}` to `{target_ty}`"),
                    ));
                }
                target_ty.clone()
            }
            ExprKind::Unary { op, expr: inner } => {
                let raw_ty = self.check_expr(inner)?;
                let val_ty = raw_ty.decay();
                match op {
                    UnaryOp::Neg | UnaryOp::Plus => {
                        if !val_ty.is_integer() {
                            return Err(self.err(
                                sp,
                                format!("unary `-`/`+` requires integer operand, found `{val_ty}`"),
                            ));
                        }
                        if val_ty.int_rank() < 4 {
                            SysType::I32
                        } else {
                            val_ty
                        }
                    }
                    UnaryOp::BitNot => {
                        if !val_ty.is_integer() {
                            return Err(self.err(
                                sp,
                                format!("bitwise `~` requires integer operand, found `{val_ty}`"),
                            ));
                        }
                        val_ty
                    }
                    UnaryOp::LogNot => {
                        if !val_ty.is_scalar() {
                            return Err(self.err(
                                sp,
                                format!("logical `!` requires scalar operand, found `{val_ty}`"),
                            ));
                        }
                        SysType::I32
                    }
                    UnaryOp::Deref => match val_ty {
                        SysType::Ptr(pointee) => {
                            if *pointee == SysType::Void {
                                return Err(self.err(
                                    sp,
                                    "cannot dereference `void*` directly; cast to a typed pointer first",
                                ));
                            }
                            *pointee
                        }
                        other => {
                            return Err(self.err(
                                sp,
                                format!("cannot dereference non-pointer type `{other}`"),
                            ));
                        }
                    },
                    UnaryOp::AddrOf => {
                        if !self.is_addressable_lvalue(inner) {
                            return Err(self.err(sp, "cannot take address `&` of non-lvalue expression"));
                        }
                        SysType::Ptr(Box::new(raw_ty))
                    }
                    UnaryOp::PreInc | UnaryOp::PreDec => {
                        if !self.is_assignable_lvalue(inner) || !raw_ty.is_scalar() {
                            return Err(self.err(
                                sp,
                                "`++`/`--` requires a modifiable scalar or pointer lvalue",
                            ));
                        }
                        raw_ty
                    }
                }
            }
            ExprKind::PostIncDec { expr: inner, .. } => {
                let raw_ty = self.check_expr(inner)?;
                if !self.is_assignable_lvalue(inner) || !raw_ty.is_scalar() {
                    return Err(self.err(
                        sp,
                        "`++`/`--` requires a modifiable scalar or pointer lvalue",
                    ));
                }
                raw_ty
            }
            ExprKind::Index { base, index } => {
                let base_ty = self.check_expr(base)?;
                let idx_ty = self.check_expr(index)?.decay();
                if !idx_ty.is_integer() {
                    return Err(self.err(
                        index.span,
                        format!("array subscript must be an integer, found `{idx_ty}`"),
                    ));
                }
                match base_ty {
                    SysType::Array(elem, _) | SysType::Ptr(elem) => {
                        if *elem == SysType::Void {
                            return Err(self.err(sp, "cannot index into `void*`"));
                        }
                        *elem
                    }
                    other => {
                        return Err(self.err(
                            sp,
                            format!("subscripted value `{other}` is neither array nor pointer"),
                        ));
                    }
                }
            }
            ExprKind::Field { base, field } => {
                let base_ty = self.check_expr(base)?;
                match base_ty {
                    SysType::Struct(sname) => {
                        let layout = self.info.structs.get(&sname).ok_or_else(|| {
                            self.err(sp, format!("unknown struct `struct {sname}`"))
                        })?;
                        let fl = layout.find_field(field).ok_or_else(|| {
                            self.err(
                                sp,
                                format!("`struct {sname}` has no field named `{field}`"),
                            )
                        })?;
                        fl.ty.clone()
                    }
                    SysType::Ptr(_) => {
                        return Err(self.err(
                            sp,
                            format!("cannot use `.` on pointer type `{base_ty}`; use `->` instead"),
                        ));
                    }
                    other => {
                        return Err(self.err(
                            sp,
                            format!("member access `.{field}` on non-struct type `{other}`"),
                        ));
                    }
                }
            }
            ExprKind::PtrField { base, field } => {
                let base_ty = self.check_expr(base)?.decay();
                match base_ty {
                    SysType::Ptr(inner) => match *inner {
                        SysType::Struct(sname) => {
                            let layout = self.info.structs.get(&sname).ok_or_else(|| {
                                self.err(sp, format!("unknown struct `struct {sname}`"))
                            })?;
                            let fl = layout.find_field(field).ok_or_else(|| {
                                self.err(
                                    sp,
                                    format!("`struct {sname}` has no field named `{field}`"),
                                )
                            })?;
                            fl.ty.clone()
                        }
                        other => {
                            return Err(self.err(
                                sp,
                                format!("`->{field}` requires pointer to struct, found `{other}*`"),
                            ));
                        }
                    },
                    SysType::Struct(_) => {
                        return Err(self.err(
                            sp,
                            format!("cannot use `->` on struct value `{base_ty}`; use `.` instead"),
                        ));
                    }
                    other => {
                        return Err(self.err(
                            sp,
                            format!("`->{field}` on non-pointer type `{other}`"),
                        ));
                    }
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let l_ty = self.check_expr(lhs)?.decay();
                let r_ty = self.check_expr(rhs)?.decay();
                self.check_binary_op(*op, &l_ty, &r_ty, sp)?
            }
            ExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                let c_ty = self.check_expr(cond)?.decay();
                if !c_ty.is_scalar() {
                    return Err(self.err(cond.span, "ternary condition must be scalar"));
                }
                let t_ty = self.check_expr(then_expr)?.decay();
                let e_ty = self.check_expr(else_expr)?.decay();
                if t_ty == e_ty {
                    t_ty
                } else if t_ty.is_integer() && e_ty.is_integer() {
                    Self::common_int_type(&t_ty, &e_ty)
                } else if t_ty.is_pointer() && matches!(else_expr.kind, ExprKind::IntLit(0)) {
                    t_ty
                } else if e_ty.is_pointer() && matches!(then_expr.kind, ExprKind::IntLit(0)) {
                    e_ty
                } else {
                    return Err(self.err(
                        sp,
                        format!("incompatible branch types in `?:`: `{t_ty}` vs `{e_ty}`"),
                    ));
                }
            }
            ExprKind::Assign { op, target, value } => {
                let target_ty = self.check_expr(target)?;
                if !self.is_assignable_lvalue(target) {
                    return Err(self.err(target.span, "expression is not an assignable lvalue"));
                }
                let val_ty = self.check_expr(value)?.decay();

                match op.compound_binop() {
                    None => {
                        if let SysType::Struct(s1) = &target_ty {
                            if val_ty != SysType::Struct(s1.clone()) {
                                return Err(self.err(
                                    sp,
                                    format!("cannot assign `{val_ty}` to `{target_ty}`"),
                                ));
                            }
                        } else {
                            self.check_assign_compatible(&target_ty, &val_ty, &value.kind, sp)?;
                        }
                    }
                    Some(BinOp::Add | BinOp::Sub) if target_ty.is_pointer() => {
                        if !val_ty.is_integer() {
                            return Err(self.err(
                                sp,
                                format!("pointer `+=`/`-=` requires integer offset, found `{val_ty}`"),
                            ));
                        }
                    }
                    Some(bop) => {
                        if !target_ty.is_integer() || !val_ty.is_integer() {
                            return Err(self.err(
                                sp,
                                format!(
                                    "compound assignment `{}=` requires integer operands, found `{target_ty}` and `{val_ty}`",
                                    bop.symbol()
                                ),
                            ));
                        }
                    }
                }
                target_ty
            }
            ExprKind::Call { name, args } => {
                let Some(sig) = self.info.functions.get(name).cloned() else {
                    return Err(self.err(sp, format!("call to undeclared function `{name}`")));
                };
                if args.len() != sig.params.len() {
                    return Err(self.err(
                        sp,
                        format!(
                            "function `{name}` expects {} arguments, got {}",
                            sig.params.len(),
                            args.len()
                        ),
                    ));
                }
                for (arg, expected_ty) in args.iter_mut().zip(sig.params.iter()) {
                    let arg_ty = self.check_expr(arg)?;
                    self.check_assign_compatible(expected_ty, &arg_ty, &arg.kind, arg.span)?;
                }
                sig.ret_ty
            }
            ExprKind::Intrinsic {
                kind,
                args,
                csr_imm,
                asm_template,
            } => self.check_intrinsic(*kind, args, csr_imm, asm_template, sp)?,
        };

        expr.ty = resolved_ty.clone();
        Ok(resolved_ty)
    }

    fn check_binary_op(
        &self,
        op: BinOp,
        l_ty: &SysType,
        r_ty: &SysType,
        sp: Span,
    ) -> Result<SysType, CompileError> {
        match op {
            BinOp::Add => {
                if l_ty.is_pointer() && r_ty.is_integer() {
                    return Ok(l_ty.clone());
                }
                if l_ty.is_integer() && r_ty.is_pointer() {
                    return Ok(r_ty.clone());
                }
                if l_ty.is_integer() && r_ty.is_integer() {
                    return Ok(Self::common_int_type(l_ty, r_ty));
                }
                Err(self.err(
                    sp,
                    format!("invalid operands to `+`: `{l_ty}` and `{r_ty}`"),
                ))
            }
            BinOp::Sub => {
                if l_ty.is_pointer() && r_ty.is_integer() {
                    return Ok(l_ty.clone());
                }
                if let (SysType::Ptr(lp), SysType::Ptr(rp)) = (l_ty, r_ty) {
                    if lp == rp || **lp == SysType::Void || **rp == SysType::Void {
                        return Ok(SysType::I64);
                    }
                    return Err(self.err(
                        sp,
                        format!("cannot subtract incompatible pointers `{l_ty}` and `{r_ty}`"),
                    ));
                }
                if l_ty.is_integer() && r_ty.is_integer() {
                    return Ok(Self::common_int_type(l_ty, r_ty));
                }
                Err(self.err(
                    sp,
                    format!("invalid operands to `-`: `{l_ty}` and `{r_ty}`"),
                ))
            }
            BinOp::Mul
            | BinOp::Div
            | BinOp::Rem
            | BinOp::BitAnd
            | BinOp::BitOr
            | BinOp::BitXor => {
                if l_ty.is_integer() && r_ty.is_integer() {
                    Ok(Self::common_int_type(l_ty, r_ty))
                } else {
                    Err(self.err(
                        sp,
                        format!(
                            "operator `{}` requires integer operands, found `{l_ty}` and `{r_ty}`",
                            op.symbol()
                        ),
                    ))
                }
            }
            BinOp::Shl | BinOp::Shr => {
                if l_ty.is_integer() && r_ty.is_integer() {
                    // 保留左操作数有符号/无符号语义，以便 `>>` 精确区分算术右移 `sra` 与逻辑右移 `srl`
                    if l_ty.int_rank() < 4 {
                        Ok(if l_ty.is_unsigned() {
                            SysType::U32
                        } else {
                            SysType::I32
                        })
                    } else {
                        Ok(l_ty.clone())
                    }
                } else {
                    Err(self.err(
                        sp,
                        format!(
                            "shift `{}` requires integer operands, found `{l_ty}` and `{r_ty}`",
                            op.symbol()
                        ),
                    ))
                }
            }
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                if l_ty.is_scalar() && r_ty.is_scalar() {
                    Ok(SysType::I32)
                } else {
                    Err(self.err(
                        sp,
                        format!(
                            "comparison `{}` requires scalar operands, found `{l_ty}` and `{r_ty}`",
                            op.symbol()
                        ),
                    ))
                }
            }
            BinOp::LogAnd | BinOp::LogOr => {
                if l_ty.is_scalar() && r_ty.is_scalar() {
                    Ok(SysType::I32)
                } else {
                    Err(self.err(
                        sp,
                        format!(
                            "logical `{}` requires scalar operands, found `{l_ty}` and `{r_ty}`",
                            op.symbol()
                        ),
                    ))
                }
            }
        }
    }

    fn resolve_csr_arg(&mut self, arg: &mut Expr) -> Result<u16, CompileError> {
        if let ExprKind::StrLit(s) = &arg.kind {
            arg.ty = SysType::Ptr(Box::new(SysType::U8));
            return lookup_csr_by_name(s).ok_or_else(|| {
                self.err(arg.span, format!("unknown RISC-V CSR name `{s}`"))
            });
        }
        if let ExprKind::Ident(name) = &arg.kind {
            if self.lookup_symbol(name).is_none() {
                if let Some(addr) = lookup_csr_by_name(name) {
                    arg.ty = SysType::U64;
                    return Ok(addr);
                }
            }
        }
        self.check_expr(arg)?;
        let val = self.eval_sema_const(arg)?;
        if !(0..=0x0FFF).contains(&val) {
            return Err(self.err(
                arg.span,
                format!("CSR address `0x{val:x}` out of valid 12-bit range `0x000..=0xFFF`"),
            ));
        }
        Ok(val as u16)
    }

    fn check_intrinsic(
        &mut self,
        kind: IntrinsicKind,
        args: &mut [Expr],
        csr_imm: &mut Option<u16>,
        asm_template: &mut Option<String>,
        sp: Span,
    ) -> Result<SysType, CompileError> {
        match kind {
            IntrinsicKind::MmioRead8
            | IntrinsicKind::MmioRead16
            | IntrinsicKind::MmioRead32
            | IntrinsicKind::MmioRead64 => {
                if args.len() != 1 {
                    return Err(self.err(
                        sp,
                        format!("`{}` expects 1 address argument, got {}", kind.name(), args.len()),
                    ));
                }
                let addr_ty = self.check_expr(&mut args[0])?.decay();
                if !addr_ty.is_scalar() {
                    return Err(self.err(args[0].span, "MMIO address must be an integer or pointer"));
                }
                Ok(match kind {
                    IntrinsicKind::MmioRead8 => SysType::U8,
                    IntrinsicKind::MmioRead16 => SysType::U16,
                    IntrinsicKind::MmioRead32 => SysType::U32,
                    IntrinsicKind::MmioRead64 => SysType::U64,
                    _ => unreachable!(),
                })
            }
            IntrinsicKind::MmioWrite8
            | IntrinsicKind::MmioWrite16
            | IntrinsicKind::MmioWrite32
            | IntrinsicKind::MmioWrite64 => {
                if args.len() != 2 {
                    return Err(self.err(
                        sp,
                        format!(
                            "`{}` expects 2 arguments `(addr, val)`, got {}",
                            kind.name(),
                            args.len()
                        ),
                    ));
                }
                let addr_ty = self.check_expr(&mut args[0])?.decay();
                let val_ty = self.check_expr(&mut args[1])?.decay();
                if !addr_ty.is_scalar() || !val_ty.is_scalar() {
                    return Err(self.err(sp, "MMIO write arguments must be scalar"));
                }
                Ok(SysType::Void)
            }
            IntrinsicKind::CsrRead => {
                if args.len() != 1 {
                    return Err(self.err(
                        sp,
                        format!("`csr_read` expects 1 CSR argument, got {}", args.len()),
                    ));
                }
                let addr = self.resolve_csr_arg(&mut args[0])?;
                *csr_imm = Some(addr);
                Ok(SysType::U64)
            }
            IntrinsicKind::CsrWrite | IntrinsicKind::CsrSet | IntrinsicKind::CsrClear => {
                if args.len() != 2 {
                    return Err(self.err(
                        sp,
                        format!(
                            "`{}` expects 2 arguments `(csr, val)`, got {}",
                            kind.name(),
                            args.len()
                        ),
                    ));
                }
                let addr = self.resolve_csr_arg(&mut args[0])?;
                let val_ty = self.check_expr(&mut args[1])?.decay();
                if !val_ty.is_scalar() {
                    return Err(self.err(args[1].span, "CSR write/mask operand must be scalar"));
                }
                *csr_imm = Some(addr);
                Ok(SysType::U64)
            }
            IntrinsicKind::Ecall => {
                if args.is_empty() || args.len() > 7 {
                    return Err(self.err(
                        sp,
                        format!(
                            "`ecall` expects `(sysno, ...)` with 1 to 7 arguments (standard 4-arg `ecall(sysno, arg0, arg1, arg2)`), got {}",
                            args.len()
                        ),
                    ));
                }
                for a in args {
                    let t = self.check_expr(a)?.decay();
                    if !t.is_scalar() {
                        return Err(self.err(a.span, "`ecall` arguments must be scalar"));
                    }
                }
                Ok(SysType::I64)
            }
            IntrinsicKind::InlineAsm => {
                if args.len() != 1 {
                    return Err(self.err(
                        sp,
                        format!("`asm(...)` expects 1 string literal argument, got {}", args.len()),
                    ));
                }
                if let ExprKind::StrLit(s) = &args[0].kind {
                    *asm_template = Some(s.clone());
                    args[0].ty = SysType::Ptr(Box::new(SysType::U8));
                    Ok(SysType::Void)
                } else {
                    Err(self.err(
                        args[0].span,
                        "`asm(...)` argument must be a string literal, e.g. `asm(\"wfi\")`",
                    ))
                }
            }
            IntrinsicKind::Clz
            | IntrinsicKind::Ctz
            | IntrinsicKind::Cpop
            | IntrinsicKind::Rev8
            | IntrinsicKind::OrcB => {
                if args.len() != 1 {
                    return Err(self.err(
                        sp,
                        format!("`{}` expects 1 integer argument, got {}", kind.name(), args.len()),
                    ));
                }
                let t = self.check_expr(&mut args[0])?.decay();
                if !t.is_integer() {
                    return Err(self.err(
                        args[0].span,
                        format!("`{}` requires an integer operand, found `{t}`", kind.name()),
                    ));
                }
                Ok(SysType::U64)
            }
            IntrinsicKind::Min | IntrinsicKind::Max => {
                if args.len() != 2 {
                    return Err(self.err(
                        sp,
                        format!(
                            "`{}` expects 2 integer arguments `(a, b)`, got {}",
                            kind.name(),
                            args.len()
                        ),
                    ));
                }
                let a_ty = self.check_expr(&mut args[0])?.decay();
                let b_ty = self.check_expr(&mut args[1])?.decay();
                if !a_ty.is_integer() || !b_ty.is_integer() {
                    return Err(self.err(
                        sp,
                        format!(
                            "`{}` requires integer operands, found `{a_ty}` and `{b_ty}`",
                            kind.name()
                        ),
                    ));
                }
                Ok(Self::common_int_type(&a_ty, &b_ty))
            }
            IntrinsicKind::Bset
            | IntrinsicKind::Bclr
            | IntrinsicKind::Binv
            | IntrinsicKind::Bext => {
                if args.len() != 2 {
                    return Err(self.err(
                        sp,
                        format!(
                            "`{}` expects 2 integer arguments `(x, bit)`, got {}",
                            kind.name(),
                            args.len()
                        ),
                    ));
                }
                let x_ty = self.check_expr(&mut args[0])?.decay();
                let bit_ty = self.check_expr(&mut args[1])?.decay();
                if !x_ty.is_integer() || !bit_ty.is_integer() {
                    return Err(self.err(
                        sp,
                        format!(
                            "`{}` requires integer operands `(x, bit)`, found `{x_ty}` and `{bit_ty}`",
                            kind.name()
                        ),
                    ));
                }
                Ok(SysType::U64)
            }
        }
    }
}

/// 对解析后的 `Program` 执行完整语义分析与静态类型检查，并在原地标注每个 `Expr` 的 `SysType`。
/// Run full semantic & type checking on `program`, annotating all AST expressions with resolved types.
pub fn check_program(program: &mut Program) -> Result<SemanticInfo, CompileError> {
    let mut checker = TypeChecker::new();
    checker.compute_all_structs(&program.structs)?;
    checker.register_consts(&mut program.consts)?;
    checker.register_globals(program)?;
    checker.register_functions(&program.functions)?;

    for func in &mut program.functions {
        checker.check_function(func)?;
    }

    Ok(checker.info)
}
