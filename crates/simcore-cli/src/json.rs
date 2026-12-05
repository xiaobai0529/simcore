//! Zero-Dependency RFC 8259 JSON Parser & Serializer (`json.rs`).
//!
//! Provides safe, deterministic JSON parsing and escaping without external crates,
//! powering SimCore Studio HTTP `/api/*` endpoints, benchmark JSON export, and tests.

use std::fmt::Write;

/// Escapes an arbitrary UTF-8 string into RFC 8259 JSON string contents (without outer quotes).
pub fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// Formats an arbitrary UTF-8 string as a double-quoted RFC 8259 JSON string literal.
pub fn json_quote(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 10);
    out.push('"');
    out.push_str(&json_escape(input));
    out.push('"');
    out
}

/// Formats an `f64` as a guaranteed-finite JSON number with `decimals` fractional digits.
pub fn fmt_f64(val: f64, decimals: usize) -> String {
    let safe = if val.is_finite() { val } else { 0.0 };
    format!("{safe:.decimals$}")
}

/// Formats a 64-bit address as `"0xXXXXXXXX"` (if `<= 0xffff_ffff`) or `"0xXXXXXXXXXXXXXXXX"`.
pub fn fmt_addr(addr: u64) -> String {
    if addr <= 0xffff_ffff {
        format!("0x{addr:08x}")
    } else {
        format!("0x{addr:016x}")
    }
}

/// Formats a 64-bit register value as fixed 16-nybble hex `"0x0000000000000000"`.
pub fn fmt_hex64(val: u64) -> String {
    format!("0x{val:016x}")
}

/// Parses a decimal or `0x`-prefixed hexadecimal 64-bit unsigned integer.
pub fn parse_u64_auto(raw: &str) -> Option<u64> {
    let clean: String = raw.trim().chars().filter(|&c| c != '_').collect();
    if clean.is_empty() {
        return None;
    }
    if let Some(hex) = clean.strip_prefix("0x").or_else(|| clean.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else if clean.chars().all(|c| c.is_ascii_digit()) {
        clean.parse::<u64>().ok()
    } else if clean.chars().all(|c| c.is_ascii_hexdigit()) {
        u64::from_str_radix(&clean, 16).ok()
    } else {
        None
    }
}

/// Parsed RFC 8259 JSON value tree.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    /// JSON `null`.
    Null,
    /// JSON `true` or `false`.
    Bool(bool),
    /// JSON numeric literal stored as `f64`.
    Number(f64),
    /// JSON UTF-8 string.
    Str(String),
    /// JSON ordered array.
    Array(Vec<JsonValue>),
    /// JSON key-value object.
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    /// Looks up a field by key if `self` is a [`JsonValue::Object`].
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            Self::Object(entries) => entries.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Returns `Some(&str)` if `self` is [`JsonValue::Str`].
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Returns `Some(bool)` if `self` is [`JsonValue::Bool`].
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Returns `Some(f64)` if `self` is [`JsonValue::Number`].
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// Returns `Some(u64)` if `self` is a non-negative [`JsonValue::Number`] or numeric string.
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Number(n) if *n >= 0.0 && n.is_finite() => Some(*n as u64),
            Self::Str(s) => parse_u64_auto(s),
            _ => None,
        }
    }

    /// Returns `Some(&[JsonValue])` if `self` is [`JsonValue::Array`].
    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            Self::Array(arr) => Some(arr.as_slice()),
            _ => None,
        }
    }

    /// Returns `Some(&[(String, JsonValue)])` if `self` is [`JsonValue::Object`].
    pub fn as_object(&self) -> Option<&[(String, JsonValue)]> {
        match self {
            Self::Object(obj) => Some(obj.as_slice()),
            _ => None,
        }
    }

    /// Convenience helper: looks up string field `key`.
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Self::as_str)
    }

    /// Convenience helper: looks up `u64` field `key` (accepting JSON numbers or hex strings).
    pub fn get_u64(&self, key: &str) -> Option<u64> {
        self.get(key).and_then(Self::as_u64)
    }

    /// Convenience helper: looks up `bool` field `key`.
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(Self::as_bool)
    }
}

/// Parses an RFC 8259 JSON document into a [`JsonValue`].
pub fn parse_json(src: &str) -> Result<JsonValue, String> {
    let mut parser = Parser {
        bytes: src.as_bytes(),
        pos: 0,
    };
    parser.skip_ws();
    let val = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(format!("Unexpected trailing characters at byte {}", parser.pos));
    }
    Ok(val)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b' ' | b'\t' | b'\r' | b'\n' => self.pos += 1,
                _ => break,
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => self.parse_string().map(JsonValue::Str),
            Some(b't') => {
                self.expect_bytes(b"true")?;
                Ok(JsonValue::Bool(true))
            }
            Some(b'f') => {
                self.expect_bytes(b"false")?;
                Ok(JsonValue::Bool(false))
            }
            Some(b'n') => {
                self.expect_bytes(b"null")?;
                Ok(JsonValue::Null)
            }
            Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
            other => Err(format!("Unexpected JSON token {:?} at byte {}", other, self.pos)),
        }
    }

    fn expect_bytes(&mut self, expected: &[u8]) -> Result<(), String> {
        if self.bytes.get(self.pos..self.pos + expected.len()) == Some(expected) {
            self.pos += expected.len();
            Ok(())
        } else {
            Err(format!("Invalid JSON literal at byte {}", self.pos))
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err(format!("Expected '\"' at byte {}", self.pos));
        }
        self.pos += 1;
        let mut raw_utf8 = Vec::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return String::from_utf8(raw_utf8)
                    .map_err(|e| format!("Invalid UTF-8 in JSON string: {e}"));
            }
            if b == b'\\' {
                if self.pos >= self.bytes.len() {
                    return Err("Unterminated escape in JSON string".to_string());
                }
                let esc = self.bytes[self.pos];
                self.pos += 1;
                match esc {
                    b'"' => raw_utf8.push(b'"'),
                    b'\\' => raw_utf8.push(b'\\'),
                    b'/' => raw_utf8.push(b'/'),
                    b'b' => raw_utf8.push(0x08),
                    b'f' => raw_utf8.push(0x0C),
                    b'n' => raw_utf8.push(b'\n'),
                    b'r' => raw_utf8.push(b'\r'),
                    b't' => raw_utf8.push(b'\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code)
                            && self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u")
                        {
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if (0xDC00..=0xDFFF).contains(&low) {
                                let cp = 0x10000
                                    + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                                if let Some(ch) = char::from_u32(cp) {
                                    let mut buf = [0u8; 4];
                                    raw_utf8.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                                    continue;
                                }
                            }
                            return Err("Invalid UTF-16 surrogate pair in JSON string".to_string());
                        } else if let Some(ch) = char::from_u32(code as u32) {
                            let mut buf = [0u8; 4];
                            let s = ch.encode_utf8(&mut buf);
                            raw_utf8.extend_from_slice(s.as_bytes());
                        } else {
                            return Err("Unpaired UTF-16 surrogate in JSON string".to_string());
                        }
                    }
                    other => {
                        return Err(format!("Invalid JSON escape '\\{}'", other as char));
                    }
                }
            } else {
                raw_utf8.push(b);
            }
        }
        Err("Unterminated JSON string".to_string())
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| "Truncated \\uXXXX escape".to_string())?;
        let text = std::str::from_utf8(slice).map_err(|_| "Bad \\uXXXX digits".to_string())?;
        let val = u16::from_str_radix(text, 16).map_err(|_| "Bad \\uXXXX hex".to_string())?;
        self.pos += 4;
        Ok(val)
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("Invalid JSON number at byte {}", self.pos)),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!("Malformed fraction at byte {}", self.pos));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!("Malformed exponent at byte {}", self.pos));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let slice = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "Invalid UTF-8 in number".to_string())?;
        let num = slice
            .parse::<f64>()
            .map_err(|e| format!("Invalid number '{slice}': {e}"))?;
        Ok(JsonValue::Number(num))
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.pos += 1;
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                other => {
                    return Err(format!("Expected ',' or ']', got {:?} at {}", other, self.pos));
                }
            }
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.pos += 1;
        self.skip_ws();
        let mut entries = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("Expected ':' after key '{key}' at {}", self.pos));
            }
            self.pos += 1;
            let val = self.parse_value()?;
            entries.push((key, val));
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(entries));
                }
                other => {
                    return Err(format!("Expected ',' or '}}', got {:?} at {}", other, self.pos));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_json_utf16_surrogate_pair_and_escapes() {
        let doc = r#"{"msg":"hi \uD83D\uDE80 \t\n\\","n":1e2,"ok":true}"#;
        let parsed = parse_json(doc).expect("valid JSON with surrogate pair");
        assert_eq!(parsed.get_str("msg"), Some("hi \u{1F680} \t\n\\"));
        assert_eq!(parsed.get_u64("n"), Some(100));
        assert_eq!(parsed.get_bool("ok"), Some(true));
    }

    #[test]
    fn test_parse_u64_auto_and_errors() {
        assert_eq!(parse_u64_auto("0x8000_0000"), Some(0x8000_0000));
        assert_eq!(parse_u64_auto("1_024"), Some(1024));
        assert_eq!(parse_u64_auto("0x"), None);
        assert_eq!(parse_u64_auto(""), None);
        assert!(parse_json("{\"a\":\\uD800}").is_err());
        assert!(parse_json("{\"a\":1} trailing").is_err());
    }
}
