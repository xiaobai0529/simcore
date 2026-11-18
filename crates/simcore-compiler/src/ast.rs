//! SysC 抽象语法树与类型系统定义 / Abstract Syntax Tree & Type Definitions (`ast.rs`)
//!
//! 定义 SysC 语言完整的语法节点层次结构、标量/指针/一维数组/结构体类型表示，
//! 操作系统裸机内建原语（MMIO、CSR、ECALL、Inline ASM），以及可读的 AST 结构化摘要生成器。

use std::fmt;

use crate::lexer::Span;
use crate::sema::SemanticInfo;

/// SysC 静态类型表示（面向 RV64 LP64 数据模型）/ SysC static type representation (RV64 LP64 data model).
///
/// 类型大小规则（RV64）：
/// - `void`: 0 字节（作为 `void*` 基类型时指针算术步长为 1 字节）
/// - `i8` / `u8` (`char` / `bool`): 1 字节
/// - `i16` / `u16` (`short` / `ushort`): 2 字节
/// - `i32` / `u32` (`int` / `uint`): 4 字节
/// - `i64` / `u64` (`long` / `ulong`): 8 字节
/// - `T*`: 8 字节（64 位虚拟/物理地址）
/// - `T[N]`: `sizeof(T) * N` 字节（表达式求值时退化为 `T*`）
/// - `struct Name`: 字段按自然对齐排列后的总字节数
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SysType {
    /// 空类型 `void`
    Void,
    /// 有符号 8 位整数 `i8`
    I8,
    /// 无符号 8 位整数 `u8` / `char` / `bool`
    U8,
    /// 有符号 16 位整数 `i16` / `short`
    I16,
    /// 无符号 16 位整数 `u16` / `ushort`
    U16,
    /// 有符号 32 位整数 `i32` / `int`
    I32,
    /// 无符号 32 位整数 `u32` / `uint`
    U32,
    /// 有符号 64 位整数 `i64` / `long`
    I64,
    /// 无符号 64 位整数 `u64` / `ulong`
    U64,
    /// 强类型指针 `T*`（RV64 下固定 8 字节）
    Ptr(Box<SysType>),
    /// 定长一维数组 `T[N]`
    Array(Box<SysType>, usize),
    /// 具名结构体 `struct Name`
    Struct(String),
}

impl SysType {
    /// 是否为整数类型 / Returns true if this is an integer primitive type.
    pub fn is_integer(&self) -> bool {
        matches!(
            self,
            SysType::I8
                | SysType::U8
                | SysType::I16
                | SysType::U16
                | SysType::I32
                | SysType::U32
                | SysType::I64
                | SysType::U64
        )
    }

    /// 是否为有符号整数类型 / Returns true if this is a signed integer type.
    pub fn is_signed(&self) -> bool {
        matches!(
            self,
            SysType::I8 | SysType::I16 | SysType::I32 | SysType::I64
        )
    }

    /// 是否为无符号整数或指针类型 / Returns true if unsigned integer or pointer.
    pub fn is_unsigned(&self) -> bool {
        matches!(
            self,
            SysType::U8 | SysType::U16 | SysType::U32 | SysType::U64 | SysType::Ptr(_)
        )
    }

    /// 是否为指针类型（含数组退化前判断用 `decay()`）/ Returns true if pointer type.
    pub fn is_pointer(&self) -> bool {
        matches!(self, SysType::Ptr(_))
    }

    /// 是否为标量类型（整数或指针）/ Returns true if integer or pointer (or array decaying to pointer).
    pub fn is_scalar(&self) -> bool {
        self.is_integer() || matches!(self, SysType::Ptr(_) | SysType::Array(_, _))
    }

    /// 数组到指针退化（C 标准左值转换：`T[N]` -> `T*`）/ Decay `Array(T, N)` into `Ptr(T)`.
    pub fn decay(&self) -> SysType {
        match self {
            SysType::Array(elem, _) => SysType::Ptr(elem.clone()),
            other => other.clone(),
        }
    }

    /// 若为指针或数组类型，返回指向的元素类型 / Pointee element type if pointer or array.
    pub fn pointee(&self) -> Option<&SysType> {
        match self {
            SysType::Ptr(inner) | SysType::Array(inner, _) => Some(inner),
            _ => None,
        }
    }

    /// 返回整数位宽等级（用于常规算术类型提升）/ Integer rank for usual arithmetic conversions.
    pub fn int_rank(&self) -> u8 {
        match self {
            SysType::I8 | SysType::U8 => 1,
            SysType::I16 | SysType::U16 => 2,
            SysType::I32 | SysType::U32 => 4,
            SysType::I64 | SysType::U64 | SysType::Ptr(_) => 8,
            _ => 0,
        }
    }
}

impl fmt::Display for SysType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SysType::Void => write!(f, "void"),
            SysType::I8 => write!(f, "i8"),
            SysType::U8 => write!(f, "u8"),
            SysType::I16 => write!(f, "i16"),
            SysType::U16 => write!(f, "u16"),
            SysType::I32 => write!(f, "i32"),
            SysType::U32 => write!(f, "u32"),
            SysType::I64 => write!(f, "i64"),
            SysType::U64 => write!(f, "u64"),
            SysType::Ptr(inner) => write!(f, "{inner}*"),
            SysType::Array(elem, len) => write!(f, "{elem}[{len}]"),
            SysType::Struct(name) => write!(f, "struct {name}"),
        }
    }
}

/// 二元运算符 / Binary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `*`
    Mul,
    /// `/`
    Div,
    /// `%`
    Rem,
    /// `&`
    BitAnd,
    /// `|`
    BitOr,
    /// `^`
    BitXor,
    /// `<<`
    Shl,
    /// `>>`
    Shr,
    /// `==`
    Eq,
    /// `!=`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `&&`（短路逻辑与）
    LogAnd,
    /// `||`（短路逻辑或）
    LogOr,
}

impl BinOp {
    /// 返回运算符文本符号 / Operator symbol string.
    pub const fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Rem => "%",
            BinOp::BitAnd => "&",
            BinOp::BitOr => "|",
            BinOp::BitXor => "^",
            BinOp::Shl => "<<",
            BinOp::Shr => ">>",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::LogAnd => "&&",
            BinOp::LogOr => "||",
        }
    }
}

/// 前缀一元运算符 / Prefix unary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    /// `-x` 算术取负
    Neg,
    /// `+x` 一元正号
    Plus,
    /// `!x` 逻辑非
    LogNot,
    /// `~x` 按位取反
    BitNot,
    /// `*ptr` 指针解引用
    Deref,
    /// `&lval` 取地址
    AddrOf,
    /// `++x` 前缀自增
    PreInc,
    /// `--x` 前缀自减
    PreDec,
}

/// 赋值与复合赋值运算符 / Assignment & compound assignment operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    /// `=`
    Assign,
    /// `+=`
    AddAssign,
    /// `-=`
    SubAssign,
    /// `*=`
    MulAssign,
    /// `/=`
    DivAssign,
    /// `%=`
    RemAssign,
    /// `&=`
    BitAndAssign,
    /// `|=`
    BitOrAssign,
    /// `^=`
    BitXorAssign,
    /// `<<=`
    ShlAssign,
    /// `>>=`
    ShrAssign,
}

impl AssignOp {
    /// 若为复合赋值运算符，返回对应的二元运算符 / Underlying `BinOp` if compound assignment.
    pub const fn compound_binop(self) -> Option<BinOp> {
        match self {
            AssignOp::Assign => None,
            AssignOp::AddAssign => Some(BinOp::Add),
            AssignOp::SubAssign => Some(BinOp::Sub),
            AssignOp::MulAssign => Some(BinOp::Mul),
            AssignOp::DivAssign => Some(BinOp::Div),
            AssignOp::RemAssign => Some(BinOp::Rem),
            AssignOp::BitAndAssign => Some(BinOp::BitAnd),
            AssignOp::BitOrAssign => Some(BinOp::BitOr),
            AssignOp::BitXorAssign => Some(BinOp::BitXor),
            AssignOp::ShlAssign => Some(BinOp::Shl),
            AssignOp::ShrAssign => Some(BinOp::Shr),
        }
    }
}

/// OS 与裸机硬件内建原语类别 / Built-in OS & bare-metal hardware intrinsics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntrinsicKind {
    /// `mmio_read8(addr) -> u8`
    MmioRead8,
    /// `mmio_write8(addr, val) -> void`
    MmioWrite8,
    /// `mmio_read16(addr) -> u16`
    MmioRead16,
    /// `mmio_write16(addr, val) -> void`
    MmioWrite16,
    /// `mmio_read32(addr) -> u32`
    MmioRead32,
    /// `mmio_write32(addr, val) -> void`
    MmioWrite32,
    /// `mmio_read64(addr) -> u64`
    MmioRead64,
    /// `mmio_write64(addr, val) -> void`
    MmioWrite64,
    /// `csr_read(csr) -> u64`
    CsrRead,
    /// `csr_write(csr, val) -> u64`
    CsrWrite,
    /// `csr_set(csr, val) -> u64`
    CsrSet,
    /// `csr_clear(csr, val) -> u64`
    CsrClear,
    /// `ecall(sysno, arg0, arg1, arg2) -> i64`（支持 `sysno` + `0..=6` 个参数）
    Ecall,
    /// `asm("...") -> void` 内联汇编透传
    InlineAsm,
    /// RVA23 `Zbb` 前导零计数 `clz(x) -> u64`
    Clz,
    /// RVA23 `Zbb` 尾随零计数 `ctz(x) -> u64`
    Ctz,
    /// RVA23 `Zbb` 置位比特计数 `cpop(x) -> u64`
    Cpop,
    /// RVA23 `Zbb` 64 位字节序反转 `rev8(x) -> u64`
    Rev8,
    /// RVA23 `Zbb` 字节内按位或归约 `orc_b(x) -> u64` (`orc.b`)
    OrcB,
    /// RVA23 `Zbb` 硬件最小值 `min(a, b)` (`min` / `minu`)
    Min,
    /// RVA23 `Zbb` 硬件最大值 `max(a, b)` (`max` / `maxu`)
    Max,
    /// RVA23 `Zbs` 单比特置位 `bset(x, bit) -> u64` (`bset` / `bseti`)
    Bset,
    /// RVA23 `Zbs` 单比特清零 `bclr(x, bit) -> u64` (`bclr` / `bclri`)
    Bclr,
    /// RVA23 `Zbs` 单比特翻转 `binv(x, bit) -> u64` (`binv` / `binvi`)
    Binv,
    /// RVA23 `Zbs` 单比特提取 `bext(x, bit) -> u64` (`bext` / `bexti`)
    Bext,
}

impl IntrinsicKind {
    /// 从函数标识符识别内建原语 / Match identifier name to built-in intrinsic.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "mmio_read8" => Some(Self::MmioRead8),
            "mmio_write8" => Some(Self::MmioWrite8),
            "mmio_read16" => Some(Self::MmioRead16),
            "mmio_write16" => Some(Self::MmioWrite16),
            "mmio_read32" => Some(Self::MmioRead32),
            "mmio_write32" => Some(Self::MmioWrite32),
            "mmio_read64" => Some(Self::MmioRead64),
            "mmio_write64" => Some(Self::MmioWrite64),
            "csr_read" => Some(Self::CsrRead),
            "csr_write" => Some(Self::CsrWrite),
            "csr_set" => Some(Self::CsrSet),
            "csr_clear" => Some(Self::CsrClear),
            "ecall" => Some(Self::Ecall),
            "asm" => Some(Self::InlineAsm),
            "clz" => Some(Self::Clz),
            "ctz" => Some(Self::Ctz),
            "cpop" => Some(Self::Cpop),
            "rev8" => Some(Self::Rev8),
            "orc_b" => Some(Self::OrcB),
            "min" => Some(Self::Min),
            "max" => Some(Self::Max),
            "bset" => Some(Self::Bset),
            "bclr" => Some(Self::Bclr),
            "binv" => Some(Self::Binv),
            "bext" => Some(Self::Bext),
            _ => None,
        }
    }

    /// 返回内建原语源码名称 / Canonical source name of the intrinsic.
    pub const fn name(self) -> &'static str {
        match self {
            Self::MmioRead8 => "mmio_read8",
            Self::MmioWrite8 => "mmio_write8",
            Self::MmioRead16 => "mmio_read16",
            Self::MmioWrite16 => "mmio_write16",
            Self::MmioRead32 => "mmio_read32",
            Self::MmioWrite32 => "mmio_write32",
            Self::MmioRead64 => "mmio_read64",
            Self::MmioWrite64 => "mmio_write64",
            Self::CsrRead => "csr_read",
            Self::CsrWrite => "csr_write",
            Self::CsrSet => "csr_set",
            Self::CsrClear => "csr_clear",
            Self::Ecall => "ecall",
            Self::InlineAsm => "asm",
            Self::Clz => "clz",
            Self::Ctz => "ctz",
            Self::Cpop => "cpop",
            Self::Rev8 => "rev8",
            Self::OrcB => "orc_b",
            Self::Min => "min",
            Self::Max => "max",
            Self::Bset => "bset",
            Self::Bclr => "bclr",
            Self::Binv => "binv",
            Self::Bext => "bext",
        }
    }
}

/// 携带类型标注与源码位置的表达式节点 / Expression AST node with resolved type and span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expr {
    /// 表达式具体形态 / Expression variant
    pub kind: ExprKind,
    /// 源码跨度 / Source span
    pub span: Span,
    /// 语义分析阶段推导并回填的静态类型 / Resolved static type (filled by `sema`)
    pub ty: SysType,
}

impl Expr {
    /// 创建尚未完成语义类型推导的表达式节点 / Create an untyped expression node during parsing.
    pub fn new(kind: ExprKind, span: Span) -> Self {
        Self {
            kind,
            span,
            ty: SysType::Void,
        }
    }
}

/// 表达式语法分支 / Expression AST variants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprKind {
    /// 整数字面量（64 位无符号位模式）/ Integer literal
    IntLit(u64),
    /// 字符字面量 / Character literal
    CharLit(u8),
    /// 字符串字面量 / String literal (`char*` / `u8*`)
    StrLit(String),
    /// 变量或常量标识符 / Variable or constant identifier
    Ident(String),
    /// 二元运算 / Binary operation
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// 前缀一元运算 / Prefix unary operation
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    /// 赋值或复合赋值表达式 / Assignment or compound assignment
    Assign {
        op: AssignOp,
        target: Box<Expr>,
        value: Box<Expr>,
    },
    /// 后缀自增/自减 `x++` / `x--`
    PostIncDec {
        is_inc: bool,
        expr: Box<Expr>,
    },
    /// 显式类型转换 `(Type)expr`
    Cast {
        target_ty: SysType,
        expr: Box<Expr>,
    },
    /// `sizeof(Type)`
    SizeofType(SysType),
    /// `sizeof(expr)`
    SizeofExpr(Box<Expr>),
    /// 三元条件表达式 `cond ? then_expr : else_expr`
    Ternary {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
    },
    /// 普通函数调用 `func(a, b)`
    Call {
        name: String,
        args: Vec<Expr>,
    },
    /// 数组或指针下标访问 `base[index]`
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
    },
    /// 结构体值成员访问 `s.field`
    Field {
        base: Box<Expr>,
        field: String,
    },
    /// 结构体指针成员访问 `p->field`
    PtrField {
        base: Box<Expr>,
        field: String,
    },
    /// OS 裸机内建原语调用 / OS & bare-metal intrinsic call
    Intrinsic {
        kind: IntrinsicKind,
        args: Vec<Expr>,
        /// 编译期解析后的 12 位 CSR 地址（仅用于 `csr_*`）
        csr_imm: Option<u16>,
        /// 内联汇编指令模板字符串（仅用于 `asm(...)`）
        asm_template: Option<String>,
    },
}

/// 局部变量初始化器 / Local variable initializer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VarInit {
    /// 单个标量/结构体表达式初始化 `int x = 10;`
    Scalar(Expr),
    /// 一维数组初始化列表 `int a[4] = {1, 2, 3, 4};`
    ArrayList(Vec<Expr>),
}

/// 单个局部变量声明项 / A single local variable declarator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalVarDecl {
    pub name: String,
    pub ty: SysType,
    pub init: Option<VarInit>,
    pub span: Span,
}

/// 语句节点 / Statement AST node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stmt {
    /// 复合语句块 `{ ... }`
    Block(Vec<Stmt>, Span),
    /// 局部变量声明（支持逗号分隔多变量 `int a = 1, b = 2;`）
    VarDecl(Vec<LocalVarDecl>, Span),
    /// 局部编译期常量声明 `const N = 16;`
    ConstDecl(ConstDecl),
    /// 条件分支 `if (cond) then_branch else else_branch`
    If {
        cond: Expr,
        then_branch: Box<Stmt>,
        else_branch: Option<Box<Stmt>>,
        span: Span,
    },
    /// 当型循环 `while (cond) body`
    While {
        cond: Expr,
        body: Box<Stmt>,
        span: Span,
    },
    /// 计数循环 `for (init; cond; step) body`
    For {
        init: Option<Box<Stmt>>,
        cond: Option<Expr>,
        step: Option<Expr>,
        body: Box<Stmt>,
        span: Span,
    },
    /// 跳出当前循环 `break;`
    Break(Span),
    /// 跳至下一次循环迭代 `continue;`
    Continue(Span),
    /// 函数返回 `return expr;`
    Return(Option<Expr>, Span),
    /// 表达式语句（含赋值、函数调用、内建原语等）`expr;`
    Expr(Expr),
    /// 空语句 `;`
    Empty(Span),
}

/// 编译期常量声明 `const NAME = expr;` / Compile-time constant declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstDecl {
    pub name: String,
    pub ty: Option<SysType>,
    pub expr: Expr,
    /// 编译期求值结果（64 位有符号/无符号位模式）
    pub value: i64,
    pub span: Span,
}

/// 结构体字段声明 / Struct field declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructField {
    pub name: String,
    pub ty: SysType,
    pub span: Span,
}

/// 结构体类型定义 `struct Name { ... };` / Struct definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructDef {
    pub name: String,
    pub fields: Vec<StructField>,
    pub span: Span,
}

/// 全局变量初始化器 / Global variable initializer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlobalInit {
    /// 编译期整数常量初始化 `int g = 42;`
    Scalar(Expr),
    /// 一维数组常量初始化列表 `int arr[4] = {1, 2, 3, 4};`
    ArrayList(Vec<Expr>),
}

/// 全局变量声明 / Global variable declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalDecl {
    pub name: String,
    pub ty: SysType,
    pub init: Option<GlobalInit>,
    pub span: Span,
}

/// 函数形参声明 / Function parameter declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamDecl {
    pub name: String,
    pub ty: SysType,
    pub span: Span,
}

/// 函数定义或前向原型声明 / Function definition or forward prototype.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuncDecl {
    pub name: String,
    pub params: Vec<ParamDecl>,
    pub ret_ty: SysType,
    pub body: Vec<Stmt>,
    /// 若为 `int foo(int x);` 前向原型声明则为 `true`
    pub is_prototype: bool,
    pub span: Span,
}

/// 顶层声明枚举 / Top-level declaration item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopDecl {
    Const(ConstDecl),
    Struct(StructDef),
    Global(GlobalDecl),
    Func(FuncDecl),
}

/// 完整 SysC 编译单元 AST / Root AST node representing a complete SysC translation unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub consts: Vec<ConstDecl>,
    pub structs: Vec<StructDef>,
    pub globals: Vec<GlobalDecl>,
    pub functions: Vec<FuncDecl>,
}

/// 生成包含结构体内存布局、全局符号与函数语法树的可读 AST 摘要（供 CLI 与 Web 工作台展示）。
/// Produce a structured, human-readable AST & type-layout summary for `CompileOutput::ast_summary`.
pub fn summarize_ast(program: &Program, sema: &SemanticInfo) -> String {
    let mut out = String::new();
    out.push_str("=== SysC Abstract Syntax Tree & Layout Summary ===\n");

    if !program.consts.is_empty() {
        out.push_str("Constants:\n");
        for c in &program.consts {
            let val = sema.consts.get(&c.name).copied().unwrap_or(c.value);
            out.push_str(&format!(
                "  const {} = {} (0x{:x})\n",
                c.name, val, val as u64
            ));
        }
    }

    if !program.structs.is_empty() {
        out.push_str("Structs:\n");
        for s in &program.structs {
            if let Some(layout) = sema.structs.get(&s.name) {
                out.push_str(&format!(
                    "  struct {} (size={}B, align={}B):\n",
                    s.name, layout.size, layout.align
                ));
                for f in &layout.fields {
                    out.push_str(&format!(
                        "    +0x{:02x} {}: {}\n",
                        f.offset, f.name, f.ty
                    ));
                }
            }
        }
    }

    if !program.globals.is_empty() {
        out.push_str("Globals:\n");
        for g in &program.globals {
            out.push_str(&format!("  global {}: {}\n", g.name, g.ty));
        }
    }

    out.push_str("Functions:\n");
    for func in &program.functions {
        if func.is_prototype {
            continue;
        }
        let params_str = func
            .params
            .iter()
            .map(|p| format!("{}: {}", p.name, p.ty))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "  fn {}({}) -> {} [line {}]:\n",
            func.name, params_str, func.ret_ty, func.span.line
        ));
        for stmt in &func.body {
            summarize_stmt(stmt, 2, &mut out);
        }
    }

    out
}

fn summarize_stmt(stmt: &Stmt, indent: usize, out: &mut String) {
    let pad = "  ".repeat(indent);
    match stmt {
        Stmt::Block(stmts, _) => {
            out.push_str(&format!("{pad}Block({} stmts)\n", stmts.len()));
            for s in stmts {
                summarize_stmt(s, indent + 1, out);
            }
        }
        Stmt::VarDecl(decls, _) => {
            for d in decls {
                let has_init = if d.init.is_some() { " = <init>" } else { "" };
                out.push_str(&format!("{pad}VarDecl({}: {}{})\n", d.name, d.ty, has_init));
            }
        }
        Stmt::ConstDecl(c) => {
            out.push_str(&format!("{pad}ConstDecl({} = {})\n", c.name, c.value));
        }
        Stmt::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            out.push_str(&format!("{pad}If(cond: {}):\n", cond.ty));
            summarize_stmt(then_branch, indent + 1, out);
            if let Some(eb) = else_branch {
                out.push_str(&format!("{pad}Else:\n"));
                summarize_stmt(eb, indent + 1, out);
            }
        }
        Stmt::While { cond, body, .. } => {
            out.push_str(&format!("{pad}While(cond: {}):\n", cond.ty));
            summarize_stmt(body, indent + 1, out);
        }
        Stmt::For { body, .. } => {
            out.push_str(&format!("{pad}For:\n"));
            summarize_stmt(body, indent + 1, out);
        }
        Stmt::Break(_) => out.push_str(&format!("{pad}Break\n")),
        Stmt::Continue(_) => out.push_str(&format!("{pad}Continue\n")),
        Stmt::Return(Some(e), _) => out.push_str(&format!("{pad}Return({})\n", e.ty)),
        Stmt::Return(None, _) => out.push_str(&format!("{pad}Return(void)\n")),
        Stmt::Expr(e) => {
            let label = match &e.kind {
                ExprKind::Assign { .. } => "Assign",
                ExprKind::Call { name, .. } => return out.push_str(&format!("{pad}Call({name}) -> {}\n", e.ty)),
                ExprKind::Intrinsic { kind, .. } => {
                    return out.push_str(&format!("{pad}Intrinsic({}) -> {}\n", kind.name(), e.ty))
                }
                _ => "Expr",
            };
            out.push_str(&format!("{pad}{label}({})\n", e.ty));
        }
        Stmt::Empty(_) => {}
    }
}
