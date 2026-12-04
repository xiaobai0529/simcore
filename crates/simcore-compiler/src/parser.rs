//! Phase 2a: SysC 递归下降与算符优先语法分析器 / Recursive-Descent & Precedence Parser (`parser.rs`)
//!
//! 将词法单元序列解析为结构化 `Program` AST，支持：
//! - 顶层编译期常量 `const NAME = expr;`、结构体 `struct Name { ... };`、全局变量与一维数组
//! - C 风格函数声明 `int main(int argc) { ... }` 以及 `fn` 别名语法 `fn main(int argc) -> int`
//! - 完整 C 运算符优先级（赋值、三元、`||`、`&&`、`|`、`^`、`&`、`==/!=`、`</<=/>/>=`、`<< / >>`、`+/-`、`* / %`、前缀一元与类型强转、后缀下标/调用/成员访问）
//! - 编译期常量表达式求值（用于数组维度如 `const N = 32; int buf[N];`）

use std::collections::{HashMap, HashSet};

use crate::ast::{
    AssignOp, BinOp, ConstDecl, Expr, ExprKind, FuncDecl, GlobalDecl, GlobalInit, IntrinsicKind,
    LocalVarDecl, ParamDecl, Program, Stmt, StructDef, StructField, SysType, UnaryOp, VarInit,
};
use crate::lexer::{Span, Token, TokenKind};
use crate::{CompileError, ErrorStage};

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    struct_names: HashSet<String>,
    const_env: HashMap<String, i64>,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        // 预扫描所有 `struct Name` 标识符，使 `Name*` 或 `struct Name*` 均可识别为合法结构体类型
        let mut struct_names = HashSet::new();
        for i in 0..tokens.len().saturating_sub(1) {
            if tokens[i].kind == TokenKind::KwStruct {
                if let TokenKind::Ident(name) = &tokens[i + 1].kind {
                    struct_names.insert(name.clone());
                }
            }
        }
        Self {
            tokens,
            pos: 0,
            struct_names,
            const_env: HashMap::new(),
        }
    }

    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().expect("token stream must end with Eof"))
    }

    fn peek_kind(&self) -> &TokenKind {
        &self.peek().kind
    }

    fn peek_at(&self, offset: usize) -> &TokenKind {
        self.tokens
            .get(self.pos + offset)
            .map(|t| &t.kind)
            .unwrap_or(&TokenKind::Eof)
    }

    fn span(&self) -> Span {
        self.peek().span
    }

    fn is_eof(&self) -> bool {
        self.peek_kind() == &TokenKind::Eof
    }

    fn advance(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn eat(&mut self, expected: &TokenKind) -> bool {
        if self.peek_kind() == expected {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, expected: &TokenKind) -> Result<Token, CompileError> {
        if self.peek_kind() == expected {
            Ok(self.advance())
        } else {
            let sp = self.span();
            Err(self.err(
                sp,
                format!(
                    "expected {}, found {}",
                    expected.describe(),
                    self.peek_kind().describe()
                ),
            ))
        }
    }

    fn expect_ident(&mut self) -> Result<(String, Span), CompileError> {
        let sp = self.span();
        match self.peek_kind().clone() {
            TokenKind::Ident(name) => {
                self.advance();
                Ok((name, sp))
            }
            other => Err(self.err(
                sp,
                format!("expected identifier, found {}", other.describe()),
            )),
        }
    }

    fn err(&self, span: Span, msg: impl Into<String>) -> CompileError {
        CompileError {
            stage: ErrorStage::Parser,
            line: span.line,
            col: span.col,
            message: msg.into(),
        }
    }

    // ========================================================================
    // 编译期常量表达式求值（用于 `const` 与数组长度 `T[N]`）
    // ========================================================================

    fn eval_const_expr(&self, expr: &Expr) -> Result<i64, CompileError> {
        Ok(self.eval_const_typed(expr)?.0)
    }

    fn eval_const_typed(&self, expr: &Expr) -> Result<(i64, bool), CompileError> {
        match &expr.kind {
            ExprKind::IntLit(v) => Ok((*v as i64, *v > i64::MAX as u64)),
            ExprKind::CharLit(c) => Ok((*c as i64, true)),
            ExprKind::Ident(name) => self
                .const_env
                .get(name)
                .copied()
                .map(|v| (v, false))
                .ok_or_else(|| {
                    self.err(
                        expr.span,
                        format!("`{name}` is not a compile-time constant"),
                    )
                }),
            ExprKind::Cast { target_ty, expr: inner } => {
                let (v, _) = self.eval_const_typed(inner)?;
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
                let (v, u) = self.eval_const_typed(inner)?;
                match op {
                    UnaryOp::Neg => Ok((v.wrapping_neg(), u)),
                    UnaryOp::Plus => Ok((v, u)),
                    UnaryOp::BitNot => Ok((!v, u)),
                    UnaryOp::LogNot => Ok((i64::from(v == 0), false)),
                    _ => Err(self.err(
                        expr.span,
                        "unsupported unary operator in compile-time constant expression",
                    )),
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                if *op == BinOp::LogAnd {
                    let (l, _) = self.eval_const_typed(lhs)?;
                    if l == 0 {
                        return Ok((0, false));
                    }
                    let (r, _) = self.eval_const_typed(rhs)?;
                    return Ok((i64::from(r != 0), false));
                }
                if *op == BinOp::LogOr {
                    let (l, _) = self.eval_const_typed(lhs)?;
                    if l != 0 {
                        return Ok((1, false));
                    }
                    let (r, _) = self.eval_const_typed(rhs)?;
                    return Ok((i64::from(r != 0), false));
                }
                let (l, lu) = self.eval_const_typed(lhs)?;
                let (r, ru) = self.eval_const_typed(rhs)?;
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
                let (c, _) = self.eval_const_typed(cond)?;
                if c != 0 {
                    self.eval_const_typed(then_expr)
                } else {
                    self.eval_const_typed(else_expr)
                }
            }
            _ => Err(self.err(expr.span, "expression is not a compile-time constant")),
        }
    }

    // ========================================================================
    // 类型说明符解析 / Type Specifier Parsing
    // ========================================================================

    fn is_primitive_type_token(kind: &TokenKind) -> bool {
        matches!(
            kind,
            TokenKind::KwVoid
                | TokenKind::KwI8
                | TokenKind::KwU8
                | TokenKind::KwChar
                | TokenKind::KwBool
                | TokenKind::KwI16
                | TokenKind::KwU16
                | TokenKind::KwShort
                | TokenKind::KwUshort
                | TokenKind::KwI32
                | TokenKind::KwInt
                | TokenKind::KwU32
                | TokenKind::KwUint
                | TokenKind::KwI64
                | TokenKind::KwLong
                | TokenKind::KwU64
                | TokenKind::KwUlong
                | TokenKind::KwUnsigned
                | TokenKind::KwSigned
                | TokenKind::KwVolatile
                | TokenKind::KwStruct
        )
    }

    /// 判断当前位置是否开始一个局部变量类型声明（避免与乘法表达式 `a * b` 冲突）
    fn starts_local_type_decl(&self) -> bool {
        let k = self.peek_kind();
        if Self::is_primitive_type_token(k) {
            return true;
        }
        if k == &TokenKind::KwConst {
            // `const IDENT = ...` 由 `ConstDecl` 分支处理；`const Type ...` 属于带限定符的变量声明
            if matches!(self.peek_at(1), TokenKind::Ident(_)) && self.peek_at(2) == &TokenKind::Eq {
                return false;
            }
            return true;
        }
        if let TokenKind::Ident(name) = k {
            if self.struct_names.contains(name) {
                // `StructName var` 或 `StructName* var`
                let mut idx = 1;
                while self.peek_at(idx) == &TokenKind::Star {
                    idx += 1;
                }
                if matches!(self.peek_at(idx), TokenKind::Ident(_)) {
                    return true;
                }
            }
        }
        false
    }

    /// 解析基础类型及任意级指针 `*`（如 `const unsigned long*`、`struct Node*`、`int**`）
    fn parse_type(&mut self) -> Result<SysType, CompileError> {
        let sp = self.span();

        // 跳过可选类型限定符 `const` / `volatile`
        while matches!(self.peek_kind(), TokenKind::KwConst | TokenKind::KwVolatile) {
            self.advance();
        }

        let base = match self.peek_kind().clone() {
            TokenKind::KwVoid => {
                self.advance();
                SysType::Void
            }
            TokenKind::KwI8 => {
                self.advance();
                SysType::I8
            }
            TokenKind::KwU8 | TokenKind::KwChar | TokenKind::KwBool => {
                self.advance();
                SysType::U8
            }
            TokenKind::KwI16 | TokenKind::KwShort => {
                self.advance();
                SysType::I16
            }
            TokenKind::KwU16 | TokenKind::KwUshort => {
                self.advance();
                SysType::U16
            }
            TokenKind::KwI32 | TokenKind::KwInt => {
                self.advance();
                SysType::I32
            }
            TokenKind::KwU32 | TokenKind::KwUint => {
                self.advance();
                SysType::U32
            }
            TokenKind::KwI64 => {
                self.advance();
                SysType::I64
            }
            TokenKind::KwLong => {
                self.advance();
                // 兼容 `long int` / `long long`
                let _ = self.eat(&TokenKind::KwLong);
                let _ = self.eat(&TokenKind::KwInt);
                SysType::I64
            }
            TokenKind::KwU64 | TokenKind::KwUlong => {
                self.advance();
                SysType::U64
            }
            TokenKind::KwUnsigned => {
                self.advance();
                match self.peek_kind() {
                    TokenKind::KwChar | TokenKind::KwU8 => {
                        self.advance();
                        SysType::U8
                    }
                    TokenKind::KwShort => {
                        self.advance();
                        let _ = self.eat(&TokenKind::KwInt);
                        SysType::U16
                    }
                    TokenKind::KwLong => {
                        self.advance();
                        let _ = self.eat(&TokenKind::KwLong);
                        let _ = self.eat(&TokenKind::KwInt);
                        SysType::U64
                    }
                    TokenKind::KwInt => {
                        self.advance();
                        SysType::U32
                    }
                    _ => SysType::U32,
                }
            }
            TokenKind::KwSigned => {
                self.advance();
                match self.peek_kind() {
                    TokenKind::KwChar => {
                        self.advance();
                        SysType::I8
                    }
                    TokenKind::KwShort => {
                        self.advance();
                        let _ = self.eat(&TokenKind::KwInt);
                        SysType::I16
                    }
                    TokenKind::KwLong => {
                        self.advance();
                        let _ = self.eat(&TokenKind::KwLong);
                        let _ = self.eat(&TokenKind::KwInt);
                        SysType::I64
                    }
                    TokenKind::KwInt => {
                        self.advance();
                        SysType::I32
                    }
                    _ => SysType::I32,
                }
            }
            TokenKind::KwStruct => {
                self.advance();
                let (sname, _) = self.expect_ident()?;
                self.struct_names.insert(sname.clone());
                SysType::Struct(sname)
            }
            TokenKind::Ident(ref name) if self.struct_names.contains(name) => {
                let sname = name.clone();
                self.advance();
                SysType::Struct(sname)
            }
            other => {
                return Err(self.err(
                    sp,
                    format!("expected type specifier, found {}", other.describe()),
                ));
            }
        };

        // 跳过类型后的可选 `const` / `volatile` 并消费指针 `*`
        let mut ty = base;
        loop {
            while matches!(self.peek_kind(), TokenKind::KwConst | TokenKind::KwVolatile) {
                self.advance();
            }
            if self.eat(&TokenKind::Star) {
                ty = SysType::Ptr(Box::new(ty));
            } else {
                break;
            }
        }

        Ok(ty)
    }

    /// 解析可选数组维度后缀 `[N]`（或函数参数中的 `[]` 退化为指针）
    fn parse_array_suffix(
        &mut self,
        base_ty: SysType,
        allow_unsized_param: bool,
    ) -> Result<SysType, CompileError> {
        if !self.eat(&TokenKind::LBracket) {
            return Ok(base_ty);
        }
        if allow_unsized_param && self.eat(&TokenKind::RBracket) {
            return Ok(SysType::Ptr(Box::new(base_ty)));
        }
        let len_sp = self.span();
        let len_expr = self.parse_expr()?;
        self.expect(&TokenKind::RBracket)?;
        let len_val = self.eval_const_expr(&len_expr)?;
        if len_val <= 0 {
            return Err(self.err(
                len_sp,
                format!("array length must be positive, got {len_val}"),
            ));
        }
        Ok(SysType::Array(Box::new(base_ty), len_val as usize))
    }

    // ========================================================================
    // 顶层声明解析 / Top-Level Declarations
    // ========================================================================

    fn parse_program(&mut self) -> Result<Program, CompileError> {
        let mut consts = Vec::new();
        let mut structs = Vec::new();
        let mut globals = Vec::new();
        let mut functions = Vec::new();

        while !self.is_eof() {
            if self.eat(&TokenKind::Semi) {
                continue;
            }

            // 1. 顶层 `const` 声明：`const NAME = expr;` 或 `const int NAME = expr;`
            if self.peek_kind() == &TokenKind::KwConst && self.is_const_decl_ahead() {
                let c = self.parse_const_decl()?;
                self.const_env.insert(c.name.clone(), c.value);
                consts.push(c);
                continue;
            }

            // 2. 顶层结构体定义：`struct Name { ... } [;]`
            if self.peek_kind() == &TokenKind::KwStruct
                && matches!(self.peek_at(1), TokenKind::Ident(_))
                && self.peek_at(2) == &TokenKind::LBrace
            {
                structs.push(self.parse_struct_def()?);
                continue;
            }

            // 3. `fn` 关键字别名函数声明
            if self.peek_kind() == &TokenKind::KwFn {
                functions.push(self.parse_fn_alias_decl()?);
                continue;
            }

            // 4. C 风格函数声明或全局变量声明
            let decl_span = self.span();
            let base_ty = self.parse_type()?;
            let (name, name_span) = self.expect_ident()?;

            if self.peek_kind() == &TokenKind::LParen {
                functions.push(self.parse_c_func_rest(base_ty, name, decl_span)?);
            } else {
                self.parse_global_rest(base_ty, name, name_span, &mut globals)?;
            }
        }

        Ok(Program {
            consts,
            structs,
            globals,
            functions,
        })
    }

    /// 判断 `const ...` 是否为编译期常量定义（而非 `const char* msg = "..."` 全局指针）
    fn is_const_decl_ahead(&self) -> bool {
        // `const IDENT = ...`
        if matches!(self.peek_at(1), TokenKind::Ident(_)) && self.peek_at(2) == &TokenKind::Eq {
            return true;
        }
        // `const <int_ty> IDENT = ...`（不含 `*` 指针，也不含 `[` 数组）
        let saved = self.pos;
        let mut tmp = Parser {
            tokens: self.tokens.clone(),
            pos: saved + 1,
            struct_names: self.struct_names.clone(),
            const_env: self.const_env.clone(),
        };
        if let Ok(ty) = tmp.parse_type() {
            if ty.is_integer()
                && matches!(tmp.peek_kind(), TokenKind::Ident(_))
                && tmp.peek_at(1) == &TokenKind::Eq
            {
                return true;
            }
        }
        false
    }

    fn parse_const_decl(&mut self) -> Result<ConstDecl, CompileError> {
        let sp = self.span();
        self.expect(&TokenKind::KwConst)?;

        let ty = if matches!(self.peek_kind(), TokenKind::Ident(_))
            && self.peek_at(1) == &TokenKind::Eq
        {
            None
        } else {
            Some(self.parse_type()?)
        };

        let (name, _) = self.expect_ident()?;
        self.expect(&TokenKind::Eq)?;
        let expr = self.parse_expr()?;
        self.expect(&TokenKind::Semi)?;
        let value = self.eval_const_expr(&expr)?;

        Ok(ConstDecl {
            name,
            ty,
            expr,
            value,
            span: sp,
        })
    }

    fn parse_struct_def(&mut self) -> Result<StructDef, CompileError> {
        let sp = self.span();
        self.expect(&TokenKind::KwStruct)?;
        let (name, _) = self.expect_ident()?;
        self.struct_names.insert(name.clone());
        self.expect(&TokenKind::LBrace)?;

        let mut fields = Vec::new();
        while !self.is_eof() && self.peek_kind() != &TokenKind::RBrace {
            let f_span = self.span();
            let f_base_ty = self.parse_type()?;
            let (f_name, _) = self.expect_ident()?;
            let f_ty = self.parse_array_suffix(f_base_ty, false)?;
            // 支持 `;` 或 `,` 作为结构体字段分隔符
            if !self.eat(&TokenKind::Semi) {
                let _ = self.eat(&TokenKind::Comma);
            }
            fields.push(StructField {
                name: f_name,
                ty: f_ty,
                span: f_span,
            });
        }

        self.expect(&TokenKind::RBrace)?;
        // 兼容标准 C 的可选尾部分号 `struct Foo { ... };`
        let _ = self.eat(&TokenKind::Semi);

        Ok(StructDef {
            name,
            fields,
            span: sp,
        })
    }

    fn parse_fn_alias_decl(&mut self) -> Result<FuncDecl, CompileError> {
        let sp = self.span();
        self.expect(&TokenKind::KwFn)?;

        // 形式 A: `fn name(params...) [-> RetType] { ... }`
        if matches!(self.peek_kind(), TokenKind::Ident(_)) && self.peek_at(1) == &TokenKind::LParen
        {
            let (name, _) = self.expect_ident()?;
            let params = self.parse_param_list()?;
            let ret_ty = if self.eat(&TokenKind::Arrow) {
                self.parse_type()?
            } else {
                SysType::Void
            };
            if self.eat(&TokenKind::Semi) {
                return Ok(FuncDecl {
                    name,
                    params,
                    ret_ty,
                    body: Vec::new(),
                    is_prototype: true,
                    span: sp,
                });
            }
            let body = self.parse_block_stmts()?;
            return Ok(FuncDecl {
                name,
                params,
                ret_ty,
                body,
                is_prototype: false,
                span: sp,
            });
        }

        // 形式 B: `fn int main(int argc) { ... }`
        let ret_ty = self.parse_type()?;
        let (name, _) = self.expect_ident()?;
        self.parse_c_func_rest(ret_ty, name, sp)
    }

    fn parse_c_func_rest(
        &mut self,
        ret_ty: SysType,
        name: String,
        span: Span,
    ) -> Result<FuncDecl, CompileError> {
        let params = self.parse_param_list()?;
        if self.eat(&TokenKind::Semi) {
            return Ok(FuncDecl {
                name,
                params,
                ret_ty,
                body: Vec::new(),
                is_prototype: true,
                span,
            });
        }
        let body = self.parse_block_stmts()?;
        Ok(FuncDecl {
            name,
            params,
            ret_ty,
            body,
            is_prototype: false,
            span,
        })
    }

    fn parse_param_list(&mut self) -> Result<Vec<ParamDecl>, CompileError> {
        self.expect(&TokenKind::LParen)?;
        let mut params = Vec::new();

        if self.eat(&TokenKind::RParen) {
            return Ok(params);
        }
        // 兼容 C 风格 `(void)` 空参数列表
        if self.peek_kind() == &TokenKind::KwVoid && self.peek_at(1) == &TokenKind::RParen {
            self.advance();
            self.advance();
            return Ok(params);
        }

        loop {
            let p_span = self.span();
            // 兼容 `name: Type` 与 `Type name` 两种形参语法
            if matches!(self.peek_kind(), TokenKind::Ident(_))
                && self.peek_at(1) == &TokenKind::Colon
            {
                let (p_name, _) = self.expect_ident()?;
                self.expect(&TokenKind::Colon)?;
                let p_base = self.parse_type()?;
                let p_ty = self.parse_array_suffix(p_base, true)?;
                params.push(ParamDecl {
                    name: p_name,
                    ty: p_ty,
                    span: p_span,
                });
            } else {
                let p_base = self.parse_type()?;
                let (p_name, _) = self.expect_ident()?;
                let p_ty = self.parse_array_suffix(p_base, true)?;
                params.push(ParamDecl {
                    name: p_name,
                    ty: p_ty,
                    span: p_span,
                });
            }

            if !self.eat(&TokenKind::Comma) {
                break;
            }
            if self.peek_kind() == &TokenKind::RParen {
                break;
            }
        }

        self.expect(&TokenKind::RParen)?;
        Ok(params)
    }

    fn parse_global_rest(
        &mut self,
        first_ty: SysType,
        first_name: String,
        first_span: Span,
        globals: &mut Vec<GlobalDecl>,
    ) -> Result<(), CompileError> {
        // 拆解指针以便逗号分隔多声明（如 `int a = 1, b = 2;`）复用基类型
        let elem_base = Self::strip_pointers(&first_ty);

        let mut cur_ty = self.parse_array_suffix(first_ty, false)?;
        let mut cur_name = first_name;
        let mut cur_span = first_span;

        loop {
            let init = if self.eat(&TokenKind::Eq) {
                if self.eat(&TokenKind::LBrace) {
                    let mut items = Vec::new();
                    while !self.is_eof() && self.peek_kind() != &TokenKind::RBrace {
                        items.push(self.parse_assignment_expr()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(&TokenKind::RBrace)?;
                    Some(GlobalInit::ArrayList(items))
                } else {
                    Some(GlobalInit::Scalar(self.parse_assignment_expr()?))
                }
            } else {
                None
            };

            globals.push(GlobalDecl {
                name: cur_name,
                ty: cur_ty,
                init,
                span: cur_span,
            });

            if !self.eat(&TokenKind::Comma) {
                break;
            }

            let mut next_ty = elem_base.clone();
            while self.eat(&TokenKind::Star) {
                next_ty = SysType::Ptr(Box::new(next_ty));
            }
            let (n_name, n_span) = self.expect_ident()?;
            cur_ty = self.parse_array_suffix(next_ty, false)?;
            cur_name = n_name;
            cur_span = n_span;
        }

        self.expect(&TokenKind::Semi)?;
        Ok(())
    }

    fn strip_pointers(ty: &SysType) -> SysType {
        match ty {
            SysType::Ptr(inner) => Self::strip_pointers(inner),
            other => other.clone(),
        }
    }

    // ========================================================================
    // 语句解析 / Statement Parsing
    // ========================================================================

    fn parse_block_stmts(&mut self) -> Result<Vec<Stmt>, CompileError> {
        self.expect(&TokenKind::LBrace)?;
        let saved_consts = self.const_env.clone();
        let mut stmts = Vec::new();
        while !self.is_eof() && self.peek_kind() != &TokenKind::RBrace {
            stmts.push(self.parse_stmt()?);
        }
        self.expect(&TokenKind::RBrace)?;
        self.const_env = saved_consts;
        Ok(stmts)
    }

    fn parse_stmt(&mut self) -> Result<Stmt, CompileError> {
        let sp = self.span();
        match self.peek_kind() {
            TokenKind::LBrace => {
                let stmts = self.parse_block_stmts()?;
                Ok(Stmt::Block(stmts, sp))
            }
            TokenKind::Semi => {
                self.advance();
                Ok(Stmt::Empty(sp))
            }
            TokenKind::KwIf => self.parse_if_stmt(),
            TokenKind::KwWhile => self.parse_while_stmt(),
            TokenKind::KwFor => self.parse_for_stmt(),
            TokenKind::KwBreak => {
                self.advance();
                self.expect(&TokenKind::Semi)?;
                Ok(Stmt::Break(sp))
            }
            TokenKind::KwContinue => {
                self.advance();
                self.expect(&TokenKind::Semi)?;
                Ok(Stmt::Continue(sp))
            }
            TokenKind::KwReturn => {
                self.advance();
                if self.eat(&TokenKind::Semi) {
                    Ok(Stmt::Return(None, sp))
                } else {
                    let val = self.parse_expr()?;
                    self.expect(&TokenKind::Semi)?;
                    Ok(Stmt::Return(Some(val), sp))
                }
            }
            TokenKind::KwConst if self.is_const_decl_ahead() => {
                let c = self.parse_const_decl()?;
                self.const_env.insert(c.name.clone(), c.value);
                Ok(Stmt::ConstDecl(c))
            }
            _ if self.starts_local_type_decl() => self.parse_local_var_decl(true),
            _ => {
                let expr = self.parse_expr()?;
                self.expect(&TokenKind::Semi)?;
                Ok(Stmt::Expr(expr))
            }
        }
    }

    fn parse_local_var_decl(&mut self, expect_semi: bool) -> Result<Stmt, CompileError> {
        let sp = self.span();
        let first_ty = self.parse_type()?;
        let elem_base = Self::strip_pointers(&first_ty);

        let (first_name, first_span) = self.expect_ident()?;
        let mut cur_ty = self.parse_array_suffix(first_ty, false)?;
        let mut cur_name = first_name;
        let mut cur_span = first_span;

        let mut decls = Vec::new();
        loop {
            let init = if self.eat(&TokenKind::Eq) {
                if self.eat(&TokenKind::LBrace) {
                    let mut items = Vec::new();
                    while !self.is_eof() && self.peek_kind() != &TokenKind::RBrace {
                        items.push(self.parse_assignment_expr()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(&TokenKind::RBrace)?;
                    Some(VarInit::ArrayList(items))
                } else {
                    Some(VarInit::Scalar(self.parse_assignment_expr()?))
                }
            } else {
                None
            };

            decls.push(LocalVarDecl {
                name: cur_name,
                ty: cur_ty,
                init,
                span: cur_span,
            });

            if !self.eat(&TokenKind::Comma) {
                break;
            }

            let mut next_ty = elem_base.clone();
            while self.eat(&TokenKind::Star) {
                next_ty = SysType::Ptr(Box::new(next_ty));
            }
            let (n_name, n_span) = self.expect_ident()?;
            cur_ty = self.parse_array_suffix(next_ty, false)?;
            cur_name = n_name;
            cur_span = n_span;
        }

        if expect_semi {
            self.expect(&TokenKind::Semi)?;
        }
        Ok(Stmt::VarDecl(decls, sp))
    }

    fn parse_if_stmt(&mut self) -> Result<Stmt, CompileError> {
        let sp = self.span();
        self.expect(&TokenKind::KwIf)?;
        self.expect(&TokenKind::LParen)?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::RParen)?;
        let then_branch = Box::new(self.parse_stmt()?);
        let else_branch = if self.eat(&TokenKind::KwElse) {
            Some(Box::new(self.parse_stmt()?))
        } else {
            None
        };
        Ok(Stmt::If {
            cond,
            then_branch,
            else_branch,
            span: sp,
        })
    }

    fn parse_while_stmt(&mut self) -> Result<Stmt, CompileError> {
        let sp = self.span();
        self.expect(&TokenKind::KwWhile)?;
        self.expect(&TokenKind::LParen)?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::RParen)?;
        let body = Box::new(self.parse_stmt()?);
        Ok(Stmt::While {
            cond,
            body,
            span: sp,
        })
    }

    fn parse_for_stmt(&mut self) -> Result<Stmt, CompileError> {
        let sp = self.span();
        self.expect(&TokenKind::KwFor)?;
        self.expect(&TokenKind::LParen)?;

        let saved_consts = self.const_env.clone();

        // 1. init 子句
        let init = if self.eat(&TokenKind::Semi) {
            None
        } else if self.starts_local_type_decl() {
            Some(Box::new(self.parse_local_var_decl(true)?))
        } else {
            let e = self.parse_expr()?;
            self.expect(&TokenKind::Semi)?;
            Some(Box::new(Stmt::Expr(e)))
        };

        // 2. cond 子句
        let cond = if self.eat(&TokenKind::Semi) {
            None
        } else {
            let c = self.parse_expr()?;
            self.expect(&TokenKind::Semi)?;
            Some(c)
        };

        // 3. step 子句
        let step = if self.eat(&TokenKind::RParen) {
            None
        } else {
            let s = self.parse_expr()?;
            self.expect(&TokenKind::RParen)?;
            Some(s)
        };

        let body = Box::new(self.parse_stmt()?);
        self.const_env = saved_consts;

        Ok(Stmt::For {
            init,
            cond,
            step,
            body,
            span: sp,
        })
    }

    // ========================================================================
    // 表达式解析（完整 C 运算符优先级）/ Expression Precedence Hierarchy
    // ========================================================================

    fn parse_expr(&mut self) -> Result<Expr, CompileError> {
        self.parse_assignment_expr()
    }

    /// 优先级 1：赋值与复合赋值（右结合）
    fn parse_assignment_expr(&mut self) -> Result<Expr, CompileError> {
        let lhs = self.parse_ternary_expr()?;
        let assign_op = match self.peek_kind() {
            TokenKind::Eq => Some(AssignOp::Assign),
            TokenKind::PlusEq => Some(AssignOp::AddAssign),
            TokenKind::MinusEq => Some(AssignOp::SubAssign),
            TokenKind::StarEq => Some(AssignOp::MulAssign),
            TokenKind::SlashEq => Some(AssignOp::DivAssign),
            TokenKind::PercentEq => Some(AssignOp::RemAssign),
            TokenKind::AmpEq => Some(AssignOp::BitAndAssign),
            TokenKind::PipeEq => Some(AssignOp::BitOrAssign),
            TokenKind::CaretEq => Some(AssignOp::BitXorAssign),
            TokenKind::ShlEq => Some(AssignOp::ShlAssign),
            TokenKind::ShrEq => Some(AssignOp::ShrAssign),
            _ => None,
        };

        if let Some(op) = assign_op {
            let sp = lhs.span;
            self.advance();
            let rhs = self.parse_assignment_expr()?;
            Ok(Expr::new(
                ExprKind::Assign {
                    op,
                    target: Box::new(lhs),
                    value: Box::new(rhs),
                },
                sp,
            ))
        } else {
            Ok(lhs)
        }
    }

    /// 优先级 2：三元条件运算符 `cond ? a : b`（右结合）
    fn parse_ternary_expr(&mut self) -> Result<Expr, CompileError> {
        let cond = self.parse_binary_expr(1)?;
        if self.eat(&TokenKind::Question) {
            let sp = cond.span;
            let then_expr = self.parse_expr()?;
            self.expect(&TokenKind::Colon)?;
            let else_expr = self.parse_ternary_expr()?;
            Ok(Expr::new(
                ExprKind::Ternary {
                    cond: Box::new(cond),
                    then_expr: Box::new(then_expr),
                    else_expr: Box::new(else_expr),
                },
                sp,
            ))
        } else {
            Ok(cond)
        }
    }

    /// 二元运算符优先级表（Pratt / Precedence Climbing，数值越大结合越紧）
    fn binop_prec(kind: &TokenKind) -> Option<(u8, BinOp)> {
        match kind {
            TokenKind::PipePipe => Some((1, BinOp::LogOr)),
            TokenKind::AmpAmp => Some((2, BinOp::LogAnd)),
            TokenKind::Pipe => Some((3, BinOp::BitOr)),
            TokenKind::Caret => Some((4, BinOp::BitXor)),
            TokenKind::Amp => Some((5, BinOp::BitAnd)),
            TokenKind::EqEq => Some((6, BinOp::Eq)),
            TokenKind::BangEq => Some((6, BinOp::Ne)),
            TokenKind::Lt => Some((7, BinOp::Lt)),
            TokenKind::LtEq => Some((7, BinOp::Le)),
            TokenKind::Gt => Some((7, BinOp::Gt)),
            TokenKind::GtEq => Some((7, BinOp::Ge)),
            TokenKind::Shl => Some((8, BinOp::Shl)),
            TokenKind::Shr => Some((8, BinOp::Shr)),
            TokenKind::Plus => Some((9, BinOp::Add)),
            TokenKind::Minus => Some((9, BinOp::Sub)),
            TokenKind::Star => Some((10, BinOp::Mul)),
            TokenKind::Slash => Some((10, BinOp::Div)),
            TokenKind::Percent => Some((10, BinOp::Rem)),
            _ => None,
        }
    }

    fn parse_binary_expr(&mut self, min_prec: u8) -> Result<Expr, CompileError> {
        let mut lhs = self.parse_prefix_expr()?;

        while let Some((prec, op)) = Self::binop_prec(self.peek_kind()) {
            if prec < min_prec {
                break;
            }
            let sp = lhs.span;
            self.advance();
            let rhs = self.parse_binary_expr(prec + 1)?;
            lhs = Expr::new(
                ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                sp,
            );
        }

        Ok(lhs)
    }

    /// 回溯前瞻判断 `(` 是否引导显式类型强转 `(Type)expr`
    fn try_parse_cast_type(&mut self) -> Option<SysType> {
        if self.peek_kind() != &TokenKind::LParen {
            return None;
        }
        let next = self.peek_at(1);
        let starts_type = Self::is_primitive_type_token(next)
            || matches!(next, TokenKind::KwConst)
            || matches!(next, TokenKind::Ident(name) if self.struct_names.contains(name));
        if !starts_type {
            return None;
        }

        let saved_pos = self.pos;
        self.advance(); // consume `(`
        if let Ok(ty) = self.parse_type() {
            if self.eat(&TokenKind::RParen) {
                return Some(ty);
            }
        }
        self.pos = saved_pos;
        None
    }

    /// 优先级 11：前缀一元运算、类型强转 `(Type)x`、`sizeof`
    fn parse_prefix_expr(&mut self) -> Result<Expr, CompileError> {
        let sp = self.span();

        if self.peek_kind() == &TokenKind::KwSizeof {
            self.advance();
            if let Some(ty) = self.try_parse_cast_type() {
                return Ok(Expr::new(ExprKind::SizeofType(ty), sp));
            }
            if self.eat(&TokenKind::LParen) {
                let inner = self.parse_expr()?;
                self.expect(&TokenKind::RParen)?;
                return Ok(Expr::new(ExprKind::SizeofExpr(Box::new(inner)), sp));
            }
            let inner = self.parse_prefix_expr()?;
            return Ok(Expr::new(ExprKind::SizeofExpr(Box::new(inner)), sp));
        }

        if let Some(target_ty) = self.try_parse_cast_type() {
            let operand = self.parse_prefix_expr()?;
            return Ok(Expr::new(
                ExprKind::Cast {
                    target_ty,
                    expr: Box::new(operand),
                },
                sp,
            ));
        }

        let unary_op = match self.peek_kind() {
            TokenKind::Minus => Some(UnaryOp::Neg),
            TokenKind::Plus => Some(UnaryOp::Plus),
            TokenKind::Bang => Some(UnaryOp::LogNot),
            TokenKind::Tilde => Some(UnaryOp::BitNot),
            TokenKind::Star => Some(UnaryOp::Deref),
            TokenKind::Amp => Some(UnaryOp::AddrOf),
            TokenKind::PlusPlus => Some(UnaryOp::PreInc),
            TokenKind::MinusMinus => Some(UnaryOp::PreDec),
            _ => None,
        };

        if let Some(op) = unary_op {
            self.advance();
            let operand = self.parse_prefix_expr()?;
            return Ok(Expr::new(
                ExprKind::Unary {
                    op,
                    expr: Box::new(operand),
                },
                sp,
            ));
        }

        self.parse_postfix_expr()
    }

    /// 优先级 12：后缀表达式（函数调用 `()`、数组下标 `[]`、结构体成员 `.` / `->`、后缀 `++` / `--`）
    fn parse_postfix_expr(&mut self) -> Result<Expr, CompileError> {
        let mut expr = self.parse_primary_expr()?;

        loop {
            let sp = expr.span;
            match self.peek_kind() {
                TokenKind::LParen => {
                    self.advance();
                    let mut args = Vec::new();
                    if !self.eat(&TokenKind::RParen) {
                        loop {
                            args.push(self.parse_assignment_expr()?);
                            if !self.eat(&TokenKind::Comma) {
                                break;
                            }
                        }
                        self.expect(&TokenKind::RParen)?;
                    }

                    let callee_name = match expr.kind {
                        ExprKind::Ident(name) => name,
                        _ => {
                            return Err(self.err(
                                sp,
                                "indirect function pointer call is not supported in SysC; expected function name",
                            ));
                        }
                    };

                    if let Some(intrinsic_kind) = IntrinsicKind::from_name(&callee_name) {
                        expr = Expr::new(
                            ExprKind::Intrinsic {
                                kind: intrinsic_kind,
                                args,
                                csr_imm: None,
                                asm_template: None,
                            },
                            sp,
                        );
                    } else {
                        expr = Expr::new(
                            ExprKind::Call {
                                name: callee_name,
                                args,
                            },
                            sp,
                        );
                    }
                }
                TokenKind::LBracket => {
                    self.advance();
                    let index = self.parse_expr()?;
                    self.expect(&TokenKind::RBracket)?;
                    expr = Expr::new(
                        ExprKind::Index {
                            base: Box::new(expr),
                            index: Box::new(index),
                        },
                        sp,
                    );
                }
                TokenKind::Dot => {
                    self.advance();
                    let (field, _) = self.expect_ident()?;
                    expr = Expr::new(
                        ExprKind::Field {
                            base: Box::new(expr),
                            field,
                        },
                        sp,
                    );
                }
                TokenKind::Arrow => {
                    self.advance();
                    let (field, _) = self.expect_ident()?;
                    expr = Expr::new(
                        ExprKind::PtrField {
                            base: Box::new(expr),
                            field,
                        },
                        sp,
                    );
                }
                TokenKind::PlusPlus => {
                    self.advance();
                    expr = Expr::new(
                        ExprKind::PostIncDec {
                            is_inc: true,
                            expr: Box::new(expr),
                        },
                        sp,
                    );
                }
                TokenKind::MinusMinus => {
                    self.advance();
                    expr = Expr::new(
                        ExprKind::PostIncDec {
                            is_inc: false,
                            expr: Box::new(expr),
                        },
                        sp,
                    );
                }
                _ => break,
            }
        }

        Ok(expr)
    }

    /// 优先级 13：基本表达式（字面量、标识符、括号表达式）
    fn parse_primary_expr(&mut self) -> Result<Expr, CompileError> {
        let sp = self.span();
        match self.peek_kind().clone() {
            TokenKind::IntLit(v) => {
                self.advance();
                Ok(Expr::new(ExprKind::IntLit(v), sp))
            }
            TokenKind::CharLit(c) => {
                self.advance();
                Ok(Expr::new(ExprKind::CharLit(c), sp))
            }
            TokenKind::StrLit(s) => {
                self.advance();
                Ok(Expr::new(ExprKind::StrLit(s), sp))
            }
            TokenKind::Ident(name) => {
                self.advance();
                Ok(Expr::new(ExprKind::Ident(name), sp))
            }
            TokenKind::LParen => {
                self.advance();
                let inner = self.parse_expr()?;
                self.expect(&TokenKind::RParen)?;
                Ok(inner)
            }
            other => Err(self.err(
                sp,
                format!("expected expression, found {}", other.describe()),
            )),
        }
    }
}

/// 将词法单元序列解析为完整的 SysC `Program` 抽象语法树。
/// Parse a token slice/vector into a SysC `Program` AST.
pub fn parse_program(tokens: Vec<Token>) -> Result<Program, CompileError> {
    let mut parser = Parser::new(tokens);
    parser.parse_program()
}
