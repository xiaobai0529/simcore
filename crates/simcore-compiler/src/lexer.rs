//! Stage 1: SysC 词法分析器 / Lexical Analyzer (`lexer.rs`)
//!
//! 将 SysC 源代码字符流切分为带有精确行列号定位（`line:col`）的词法单元（`Token`）序列。
//! 支持：
//! - 单行注释 `// ...` 与跨行块注释 `/* ... */`（含未闭合块注释错误定位）
//! - 十进制、十六进制（`0x`）、二进制（`0b`）、八进制（`0o`）整数字面量（支持 `_` 分隔符及 `U`/`L`/`ULL` 后缀）
//! - 字符字面量（`'A'`, `'\n'`, `'\x1b'` 等）与字符串字面量（`"Hello\n"`）
//! - 完整 C 运算符、复合赋值符、指针成员访问符 `->`、关键字与内置类型名

use crate::{CompileError, ErrorStage};

/// 源代码位置跨度（1-based 行号与列号）/ Source code location span (1-based line and column).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// 1-based 行号 / 1-based line number
    pub line: usize,
    /// 1-based 列号 / 1-based column number
    pub col: usize,
    /// 词法单元字符长度 / Length in characters
    pub len: usize,
}

impl Span {
    /// 构造新的源码位置跨度 / Construct a new source span.
    pub const fn new(line: usize, col: usize, len: usize) -> Self {
        Self { line, col, len }
    }
}

/// SysC 词法单元类别 / Token classification for the SysC language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
    // === 字面量与标识符 / Literals & Identifiers ===
    /// 标识符 / Identifier (`main`, `uart_putc`, `x`)
    Ident(String),
    /// 64 位无符号位模式整数字面量 / Integer literal (`42`, `0x1000_0000`, `0b1010`)
    IntLit(u64),
    /// 字符字面量 / Character literal (`'A'`, `'\n'`)
    CharLit(u8),
    /// 字符串字面量 / String literal (`"Hello\n"`)
    StrLit(String),

    // === 控制流与声明关键字 / Control-Flow & Declaration Keywords ===
    /// `const`
    KwConst,
    /// `struct`
    KwStruct,
    /// `fn`
    KwFn,
    /// `if`
    KwIf,
    /// `else`
    KwElse,
    /// `while`
    KwWhile,
    /// `for`
    KwFor,
    /// `break`
    KwBreak,
    /// `continue`
    KwContinue,
    /// `return`
    KwReturn,
    /// `sizeof`
    KwSizeof,

    // === 类型关键字 / Type Specifier Keywords ===
    /// `void`
    KwVoid,
    /// `i8`
    KwI8,
    /// `u8`
    KwU8,
    /// `char`
    KwChar,
    /// `bool`
    KwBool,
    /// `i16`
    KwI16,
    /// `u16`
    KwU16,
    /// `short`
    KwShort,
    /// `ushort`
    KwUshort,
    /// `i32`
    KwI32,
    /// `int`
    KwInt,
    /// `u32`
    KwU32,
    /// `uint`
    KwUint,
    /// `i64`
    KwI64,
    /// `long`
    KwLong,
    /// `u64`
    KwU64,
    /// `ulong`
    KwUlong,
    /// `unsigned`
    KwUnsigned,
    /// `signed`
    KwSigned,
    /// `volatile`
    KwVolatile,

    // === 算术、位运算、逻辑与关系运算符 / Operators ===
    /// `+`
    Plus,
    /// `-`
    Minus,
    /// `*`
    Star,
    /// `/`
    Slash,
    /// `%`
    Percent,
    /// `&`
    Amp,
    /// `|`
    Pipe,
    /// `^`
    Caret,
    /// `~`
    Tilde,
    /// `!`
    Bang,
    /// `<<`
    Shl,
    /// `>>`
    Shr,
    /// `==`
    EqEq,
    /// `!=`
    BangEq,
    /// `<`
    Lt,
    /// `<=`
    LtEq,
    /// `>`
    Gt,
    /// `>=`
    GtEq,
    /// `&&`
    AmpAmp,
    /// `||`
    PipePipe,
    /// `++`
    PlusPlus,
    /// `--`
    MinusMinus,

    // === 赋值与复合赋值运算符 / Assignment Operators ===
    /// `=`
    Eq,
    /// `+=`
    PlusEq,
    /// `-=`
    MinusEq,
    /// `*=`
    StarEq,
    /// `/=`
    SlashEq,
    /// `%=`
    PercentEq,
    /// `&=`
    AmpEq,
    /// `|=`
    PipeEq,
    /// `^=`
    CaretEq,
    /// `<<=`
    ShlEq,
    /// `>>=`
    ShrEq,

    // === 成员访问与分隔符 / Member Access & Delimiters ===
    /// `.`
    Dot,
    /// `->`
    Arrow,
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `{`
    LBrace,
    /// `}`
    RBrace,
    /// `[`
    LBracket,
    /// `]`
    RBracket,
    /// `;`
    Semi,
    /// `,`
    Comma,
    /// `:`
    Colon,
    /// `?`
    Question,

    /// 文件结束标记 / End of file
    Eof,
}

impl TokenKind {
    /// 返回词法单元的可读描述，用于语法错误提示 / Human-readable token description for diagnostics.
    pub fn describe(&self) -> String {
        match self {
            TokenKind::Ident(s) => format!("identifier `{s}`"),
            TokenKind::IntLit(v) => format!("integer `{v}`"),
            TokenKind::CharLit(c) => format!("char `'{}'`", *c as char),
            TokenKind::StrLit(_) => "string literal".to_string(),
            TokenKind::KwConst => "`const`".to_string(),
            TokenKind::KwStruct => "`struct`".to_string(),
            TokenKind::KwFn => "`fn`".to_string(),
            TokenKind::KwIf => "`if`".to_string(),
            TokenKind::KwElse => "`else`".to_string(),
            TokenKind::KwWhile => "`while`".to_string(),
            TokenKind::KwFor => "`for`".to_string(),
            TokenKind::KwBreak => "`break`".to_string(),
            TokenKind::KwContinue => "`continue`".to_string(),
            TokenKind::KwReturn => "`return`".to_string(),
            TokenKind::KwSizeof => "`sizeof`".to_string(),
            TokenKind::KwVoid => "`void`".to_string(),
            TokenKind::KwI8 => "`i8`".to_string(),
            TokenKind::KwU8 => "`u8`".to_string(),
            TokenKind::KwChar => "`char`".to_string(),
            TokenKind::KwBool => "`bool`".to_string(),
            TokenKind::KwI16 => "`i16`".to_string(),
            TokenKind::KwU16 => "`u16`".to_string(),
            TokenKind::KwShort => "`short`".to_string(),
            TokenKind::KwUshort => "`ushort`".to_string(),
            TokenKind::KwI32 => "`i32`".to_string(),
            TokenKind::KwInt => "`int`".to_string(),
            TokenKind::KwU32 => "`u32`".to_string(),
            TokenKind::KwUint => "`uint`".to_string(),
            TokenKind::KwI64 => "`i64`".to_string(),
            TokenKind::KwLong => "`long`".to_string(),
            TokenKind::KwU64 => "`u64`".to_string(),
            TokenKind::KwUlong => "`ulong`".to_string(),
            TokenKind::KwUnsigned => "`unsigned`".to_string(),
            TokenKind::KwSigned => "`signed`".to_string(),
            TokenKind::KwVolatile => "`volatile`".to_string(),
            TokenKind::Plus => "`+`".to_string(),
            TokenKind::Minus => "`-`".to_string(),
            TokenKind::Star => "`*`".to_string(),
            TokenKind::Slash => "`/`".to_string(),
            TokenKind::Percent => "`%`".to_string(),
            TokenKind::Amp => "`&`".to_string(),
            TokenKind::Pipe => "`|`".to_string(),
            TokenKind::Caret => "`^`".to_string(),
            TokenKind::Tilde => "`~`".to_string(),
            TokenKind::Bang => "`!`".to_string(),
            TokenKind::Shl => "`<<`".to_string(),
            TokenKind::Shr => "`>>`".to_string(),
            TokenKind::EqEq => "`==`".to_string(),
            TokenKind::BangEq => "`!=`".to_string(),
            TokenKind::Lt => "`<`".to_string(),
            TokenKind::LtEq => "`<=`".to_string(),
            TokenKind::Gt => "`>`".to_string(),
            TokenKind::GtEq => "`>=`".to_string(),
            TokenKind::AmpAmp => "`&&`".to_string(),
            TokenKind::PipePipe => "`||`".to_string(),
            TokenKind::PlusPlus => "`++`".to_string(),
            TokenKind::MinusMinus => "`--`".to_string(),
            TokenKind::Eq => "`=`".to_string(),
            TokenKind::PlusEq => "`+=`".to_string(),
            TokenKind::MinusEq => "`-=`".to_string(),
            TokenKind::StarEq => "`*=`".to_string(),
            TokenKind::SlashEq => "`/=`".to_string(),
            TokenKind::PercentEq => "`%=`".to_string(),
            TokenKind::AmpEq => "`&=`".to_string(),
            TokenKind::PipeEq => "`|=`".to_string(),
            TokenKind::CaretEq => "`^=`".to_string(),
            TokenKind::ShlEq => "`<<=`".to_string(),
            TokenKind::ShrEq => "`>>=`".to_string(),
            TokenKind::Dot => "`.`".to_string(),
            TokenKind::Arrow => "`->`".to_string(),
            TokenKind::LParen => "`(`".to_string(),
            TokenKind::RParen => "`)`".to_string(),
            TokenKind::LBrace => "`{`".to_string(),
            TokenKind::RBrace => "`}`".to_string(),
            TokenKind::LBracket => "`[`".to_string(),
            TokenKind::RBracket => "`]`".to_string(),
            TokenKind::Semi => "`;`".to_string(),
            TokenKind::Comma => "`,`".to_string(),
            TokenKind::Colon => "`:`".to_string(),
            TokenKind::Question => "`?`".to_string(),
            TokenKind::Eof => "end of file".to_string(),
        }
    }
}

/// 携带位置跨度信息的词法单元 / A lexed token paired with its source `Span`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    /// 词法类别 / Token category and payload
    pub kind: TokenKind,
    /// 源码行列位置 / Source location span
    pub span: Span,
}

struct Lexer<'a> {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    col: usize,
    _src: &'a str,
}

impl<'a> Lexer<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            chars: source.chars().collect(),
            pos: 0,
            line: 1,
            col: 1,
            _src: source,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_next(&self) -> Option<char> {
        self.chars.get(self.pos + 1).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.chars.get(self.pos).copied()?;
        self.pos += 1;
        if ch == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(ch)
    }

    fn err(&self, line: usize, col: usize, msg: impl Into<String>) -> CompileError {
        CompileError {
            stage: ErrorStage::Lexer,
            line,
            col,
            message: msg.into(),
        }
    }

    fn skip_whitespace_and_comments(&mut self) -> Result<(), CompileError> {
        loop {
            while let Some(ch) = self.peek() {
                if ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n' {
                    self.advance();
                } else {
                    break;
                }
            }

            if self.peek() == Some('/') && self.peek_next() == Some('/') {
                // 单行注释 `// ...`
                self.advance();
                self.advance();
                while let Some(ch) = self.peek() {
                    if ch == '\n' {
                        break;
                    }
                    self.advance();
                }
                continue;
            }

            if self.peek() == Some('/') && self.peek_next() == Some('*') {
                // 跨行块注释 `/* ... */`
                let start_line = self.line;
                let start_col = self.col;
                self.advance();
                self.advance();
                let mut closed = false;
                while let Some(ch) = self.advance() {
                    if ch == '*' && self.peek() == Some('/') {
                        self.advance();
                        closed = true;
                        break;
                    }
                }
                if !closed {
                    return Err(self.err(
                        start_line,
                        start_col,
                        "unterminated block comment `/* ... */`",
                    ));
                }
                continue;
            }

            break;
        }
        Ok(())
    }

    fn lex_escape(&mut self, start_line: usize, start_col: usize) -> Result<u8, CompileError> {
        let esc = self
            .advance()
            .ok_or_else(|| self.err(start_line, start_col, "unterminated escape sequence"))?;
        match esc {
            'n' => Ok(b'\n'),
            'r' => Ok(b'\r'),
            't' => Ok(b'\t'),
            '0' => Ok(0),
            '\\' => Ok(b'\\'),
            '\'' => Ok(b'\''),
            '"' => Ok(b'"'),
            'x' => {
                let h1 = self.advance().ok_or_else(|| {
                    self.err(start_line, start_col, "incomplete `\\xHH` hex escape")
                })?;
                let h2 = self.advance().ok_or_else(|| {
                    self.err(start_line, start_col, "incomplete `\\xHH` hex escape")
                })?;
                let d1 = h1.to_digit(16).ok_or_else(|| {
                    self.err(start_line, start_col, format!("invalid hex escape digit `{h1}`"))
                })?;
                let d2 = h2.to_digit(16).ok_or_else(|| {
                    self.err(start_line, start_col, format!("invalid hex escape digit `{h2}`"))
                })?;
                Ok(((d1 << 4) | d2) as u8)
            }
            other => Err(self.err(
                start_line,
                start_col,
                format!("unknown escape sequence `\\{other}`"),
            )),
        }
    }

    fn lex_char_lit(&mut self) -> Result<Token, CompileError> {
        let start_line = self.line;
        let start_col = self.col;
        let start_pos = self.pos;
        self.advance(); // consume opening `'`

        let ch = match self.peek() {
            None | Some('\n') | Some('\r') => {
                return Err(self.err(start_line, start_col, "unterminated character literal"));
            }
            Some('\'') => {
                return Err(self.err(start_line, start_col, "empty character literal `''`"));
            }
            Some('\\') => {
                self.advance();
                self.lex_escape(start_line, start_col)?
            }
            Some(c) => {
                self.advance();
                if !c.is_ascii() {
                    return Err(self.err(
                        start_line,
                        start_col,
                        format!("non-ASCII character literal `{c}`"),
                    ));
                }
                c as u8
            }
        };

        if self.peek() != Some('\'') {
            return Err(self.err(
                start_line,
                start_col,
                "unterminated or multi-byte character literal",
            ));
        }
        self.advance(); // consume closing `'`

        Ok(Token {
            kind: TokenKind::CharLit(ch),
            span: Span::new(start_line, start_col, self.pos - start_pos),
        })
    }

    fn lex_string_lit(&mut self) -> Result<Token, CompileError> {
        let start_line = self.line;
        let start_col = self.col;
        let start_pos = self.pos;
        self.advance(); // consume opening `"`

        let mut buf = String::new();
        loop {
            match self.peek() {
                None | Some('\n') | Some('\r') => {
                    return Err(self.err(start_line, start_col, "unterminated string literal"));
                }
                Some('"') => {
                    self.advance();
                    break;
                }
                Some('\\') => {
                    self.advance();
                    let byte = self.lex_escape(start_line, start_col)?;
                    buf.push(byte as char);
                }
                Some(_) => {
                    if let Some(c) = self.advance() {
                        buf.push(c);
                    }
                }
            }
        }

        Ok(Token {
            kind: TokenKind::StrLit(buf),
            span: Span::new(start_line, start_col, self.pos - start_pos),
        })
    }

    fn lex_number(&mut self) -> Result<Token, CompileError> {
        let start_line = self.line;
        let start_col = self.col;
        let start_pos = self.pos;

        let mut radix = 10u32;
        if self.peek() == Some('0') {
            match self.peek_next() {
                Some('x') | Some('X') => {
                    self.advance();
                    self.advance();
                    radix = 16;
                }
                Some('b') | Some('B') => {
                    self.advance();
                    self.advance();
                    radix = 2;
                }
                Some('o') | Some('O') => {
                    self.advance();
                    self.advance();
                    radix = 8;
                }
                _ => {}
            }
        }

        let mut digits = String::new();
        while let Some(ch) = self.peek() {
            if ch == '_' {
                self.advance();
                continue;
            }
            if ch.is_digit(radix) {
                digits.push(ch);
                self.advance();
            } else {
                break;
            }
        }

        if digits.is_empty() {
            return Err(self.err(
                start_line,
                start_col,
                format!("expected base-{radix} digits in integer literal"),
            ));
        }

        // 解析可选 C 整数后缀（如 `u`, `U`, `l`, `L`, `ul`, `ULL` 等）
        let mut suffix = String::new();
        while let Some(ch) = self.peek() {
            if ch.is_ascii_alphabetic() || ch.is_ascii_digit() || ch == '_' {
                suffix.push(ch);
                self.advance();
            } else {
                break;
            }
        }

        if !suffix.is_empty() {
            let valid_suffix = matches!(
                suffix.to_ascii_lowercase().as_str(),
                "u" | "l" | "ll" | "ul" | "ull" | "lu" | "llu"
            );
            if !valid_suffix {
                return Err(self.err(
                    start_line,
                    start_col,
                    format!("invalid integer literal suffix `{suffix}`"),
                ));
            }
        }

        let val = u64::from_str_radix(&digits, radix).map_err(|_| {
            self.err(
                start_line,
                start_col,
                format!("integer literal `{digits}` overflows 64-bit unsigned range"),
            )
        })?;

        Ok(Token {
            kind: TokenKind::IntLit(val),
            span: Span::new(start_line, start_col, self.pos - start_pos),
        })
    }

    fn lex_ident_or_keyword(&mut self) -> Token {
        let start_line = self.line;
        let start_col = self.col;
        let start_pos = self.pos;

        let mut ident = String::new();
        while let Some(ch) = self.peek() {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                ident.push(ch);
                self.advance();
            } else {
                break;
            }
        }

        let kind = match ident.as_str() {
            "const" => TokenKind::KwConst,
            "struct" => TokenKind::KwStruct,
            "fn" => TokenKind::KwFn,
            "if" => TokenKind::KwIf,
            "else" => TokenKind::KwElse,
            "while" => TokenKind::KwWhile,
            "for" => TokenKind::KwFor,
            "break" => TokenKind::KwBreak,
            "continue" => TokenKind::KwContinue,
            "return" => TokenKind::KwReturn,
            "sizeof" => TokenKind::KwSizeof,
            "void" => TokenKind::KwVoid,
            "i8" => TokenKind::KwI8,
            "u8" => TokenKind::KwU8,
            "char" => TokenKind::KwChar,
            "bool" => TokenKind::KwBool,
            "i16" => TokenKind::KwI16,
            "u16" => TokenKind::KwU16,
            "short" => TokenKind::KwShort,
            "ushort" => TokenKind::KwUshort,
            "i32" => TokenKind::KwI32,
            "int" => TokenKind::KwInt,
            "u32" => TokenKind::KwU32,
            "uint" => TokenKind::KwUint,
            "i64" | "isize" => TokenKind::KwI64,
            "long" => TokenKind::KwLong,
            "u64" | "usize" => TokenKind::KwU64,
            "ulong" => TokenKind::KwUlong,
            "unsigned" => TokenKind::KwUnsigned,
            "signed" => TokenKind::KwSigned,
            "volatile" => TokenKind::KwVolatile,
            "true" => TokenKind::IntLit(1),
            "false" | "NULL" | "null" => TokenKind::IntLit(0),
            _ => TokenKind::Ident(ident),
        };

        Token {
            kind,
            span: Span::new(start_line, start_col, self.pos - start_pos),
        }
    }

    fn next_token(&mut self) -> Result<Token, CompileError> {
        self.skip_whitespace_and_comments()?;

        let start_line = self.line;
        let start_col = self.col;

        let Some(ch) = self.peek() else {
            return Ok(Token {
                kind: TokenKind::Eof,
                span: Span::new(start_line, start_col, 0),
            });
        };

        if ch.is_ascii_alphabetic() || ch == '_' {
            return Ok(self.lex_ident_or_keyword());
        }
        if ch.is_ascii_digit() {
            return self.lex_number();
        }
        if ch == '\'' {
            return self.lex_char_lit();
        }
        if ch == '"' {
            return self.lex_string_lit();
        }

        // 优先匹配 3 字符运算符 / 3-char operators
        if ch == '<' && self.peek_next() == Some('<') && self.peek_at(2) == Some('=') {
            self.advance();
            self.advance();
            self.advance();
            return Ok(Token {
                kind: TokenKind::ShlEq,
                span: Span::new(start_line, start_col, 3),
            });
        }
        if ch == '>' && self.peek_next() == Some('>') && self.peek_at(2) == Some('=') {
            self.advance();
            self.advance();
            self.advance();
            return Ok(Token {
                kind: TokenKind::ShrEq,
                span: Span::new(start_line, start_col, 3),
            });
        }

        // 匹配 2 字符运算符 / 2-char operators
        if let Some(next) = self.peek_next() {
            let two_kind = match (ch, next) {
                ('+', '=') => Some(TokenKind::PlusEq),
                ('-', '=') => Some(TokenKind::MinusEq),
                ('*', '=') => Some(TokenKind::StarEq),
                ('/', '=') => Some(TokenKind::SlashEq),
                ('%', '=') => Some(TokenKind::PercentEq),
                ('&', '=') => Some(TokenKind::AmpEq),
                ('|', '=') => Some(TokenKind::PipeEq),
                ('^', '=') => Some(TokenKind::CaretEq),
                ('=', '=') => Some(TokenKind::EqEq),
                ('!', '=') => Some(TokenKind::BangEq),
                ('<', '=') => Some(TokenKind::LtEq),
                ('>', '=') => Some(TokenKind::GtEq),
                ('&', '&') => Some(TokenKind::AmpAmp),
                ('|', '|') => Some(TokenKind::PipePipe),
                ('<', '<') => Some(TokenKind::Shl),
                ('>', '>') => Some(TokenKind::Shr),
                ('-', '>') => Some(TokenKind::Arrow),
                ('+', '+') => Some(TokenKind::PlusPlus),
                ('-', '-') => Some(TokenKind::MinusMinus),
                _ => None,
            };
            if let Some(kind) = two_kind {
                self.advance();
                self.advance();
                return Ok(Token {
                    kind,
                    span: Span::new(start_line, start_col, 2),
                });
            }
        }

        // 匹配单字符运算符与分隔符 / 1-char operators & delimiters
        let single_kind = match ch {
            '+' => Some(TokenKind::Plus),
            '-' => Some(TokenKind::Minus),
            '*' => Some(TokenKind::Star),
            '/' => Some(TokenKind::Slash),
            '%' => Some(TokenKind::Percent),
            '&' => Some(TokenKind::Amp),
            '|' => Some(TokenKind::Pipe),
            '^' => Some(TokenKind::Caret),
            '~' => Some(TokenKind::Tilde),
            '!' => Some(TokenKind::Bang),
            '<' => Some(TokenKind::Lt),
            '>' => Some(TokenKind::Gt),
            '=' => Some(TokenKind::Eq),
            '.' => Some(TokenKind::Dot),
            '(' => Some(TokenKind::LParen),
            ')' => Some(TokenKind::RParen),
            '{' => Some(TokenKind::LBrace),
            '}' => Some(TokenKind::RBrace),
            '[' => Some(TokenKind::LBracket),
            ']' => Some(TokenKind::RBracket),
            ';' => Some(TokenKind::Semi),
            ',' => Some(TokenKind::Comma),
            ':' => Some(TokenKind::Colon),
            '?' => Some(TokenKind::Question),
            _ => None,
        };

        if let Some(kind) = single_kind {
            self.advance();
            return Ok(Token {
                kind,
                span: Span::new(start_line, start_col, 1),
            });
        }

        Err(self.err(
            start_line,
            start_col,
            format!("unexpected character `{ch}`"),
        ))
    }
}

/// 对 SysC 源码执行完整词法分析，返回以 `TokenKind::Eof` 结尾的 `Token` 向量。
/// Tokenize a SysC source string into a stream of `Token`s ending with `TokenKind::Eof`.
pub fn tokenize(source: &str) -> Result<Vec<Token>, CompileError> {
    let mut lexer = Lexer::new(source);
    let mut tokens = Vec::new();
    loop {
        let tok = lexer.next_token()?;
        let is_eof = tok.kind == TokenKind::Eof;
        tokens.push(tok);
        if is_eof {
            break;
        }
    }
    Ok(tokens)
}
