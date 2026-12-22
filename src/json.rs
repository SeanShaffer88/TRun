//! Strict, bounded JSON for TRun's catalog and window state. No external parser.
use std::collections::BTreeMap;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Arr(Vec<Value>),
    Obj(BTreeMap<String, Value>),
}
pub const MAX_BYTES: usize = 8 * 1024 * 1024;
pub fn parse(text: &str) -> Result<Value, String> {
    if text.len() > MAX_BYTES {
        return Err("JSON exceeds 8 MiB".into());
    }
    let mut p = Parser {
        src: text,
        pos: 0,
        nodes: 0,
    };
    let v = p.value(0)?;
    p.ws();
    if p.pos != text.len() {
        return Err(p.err("Trailing JSON data"));
    }
    Ok(v)
}
struct Parser<'a> {
    src: &'a str,
    pos: usize,
    nodes: usize,
}
impl Parser<'_> {
    fn err(&self, m: &str) -> String {
        format!("{m} at byte {}", self.pos)
    }
    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }
    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }
    fn ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.next();
        }
    }
    fn take(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.next();
            true
        } else {
            false
        }
    }
    fn expect(&mut self, c: char) -> Result<(), String> {
        if self.take(c) {
            Ok(())
        } else {
            Err(self.err("Unexpected JSON character"))
        }
    }
    fn lit(&mut self, s: &str) -> Result<(), String> {
        if self.src[self.pos..].starts_with(s) {
            self.pos += s.len();
            Ok(())
        } else {
            Err(self.err("Invalid literal"))
        }
    }
    fn value(&mut self, depth: u8) -> Result<Value, String> {
        self.ws();
        self.nodes += 1;
        if depth > 24 || self.nodes > 160000 {
            return Err(self.err("JSON nesting or value count limit exceeded"));
        }
        match self.peek() {
            Some('"') => Ok(Value::Str(self.string()?)),
            Some('n') => {
                self.lit("null")?;
                Ok(Value::Null)
            }
            Some('t') => {
                self.lit("true")?;
                Ok(Value::Bool(true))
            }
            Some('f') => {
                self.lit("false")?;
                Ok(Value::Bool(false))
            }
            Some('[') => {
                self.next();
                let mut a = vec![];
                self.ws();
                if self.take(']') {
                    return Ok(Value::Arr(a));
                }
                loop {
                    a.push(self.value(depth + 1)?);
                    self.ws();
                    if self.take(']') {
                        return Ok(Value::Arr(a));
                    }
                    self.expect(',')?;
                }
            }
            Some('{') => {
                self.next();
                let mut a = BTreeMap::new();
                self.ws();
                if self.take('}') {
                    return Ok(Value::Obj(a));
                }
                loop {
                    self.ws();
                    let k = self.string()?;
                    self.ws();
                    self.expect(':')?;
                    let v = self.value(depth + 1)?;
                    if a.insert(k, v).is_some() {
                        return Err(self.err("Duplicate object key"));
                    }
                    self.ws();
                    if self.take('}') {
                        return Ok(Value::Obj(a));
                    }
                    self.expect(',')?;
                }
            }
            Some('-' | '0'..='9') => {
                let start = self.pos;
                self.take('-');
                if self.take('0') {
                    if self.peek().is_some_and(|x| x.is_ascii_digit()) {
                        return Err(self.err("Leading zero"));
                    }
                } else {
                    let from = self.pos;
                    while self.peek().is_some_and(|x| x.is_ascii_digit()) {
                        self.next();
                    }
                    if from == self.pos {
                        return Err(self.err("Missing integer"));
                    }
                }
                self.src[start..self.pos]
                    .parse::<i64>()
                    .map(Value::Int)
                    .map_err(|_| self.err("Integer out of range"))
            }
            _ => Err(self.err("Expected JSON value")),
        }
    }
    fn hex4(&mut self) -> Result<u16, String> {
        let mut n = 0;
        for _ in 0..4 {
            n = n * 16
                + self
                    .next()
                    .and_then(|c| c.to_digit(16))
                    .ok_or_else(|| self.err("Bad Unicode escape"))? as u16;
        }
        Ok(n)
    }
    fn string(&mut self) -> Result<String, String> {
        self.expect('"')?;
        let mut s = String::new();
        loop {
            match self.next() {
                Some('"') => return Ok(s),
                Some('\\') => match self.next() {
                    Some('"') => s.push('"'),
                    Some('\\') => s.push('\\'),
                    Some('/') => s.push('/'),
                    Some('b') => s.push('\u{8}'),
                    Some('f') => s.push('\u{c}'),
                    Some('n') => s.push('\n'),
                    Some('r') => s.push('\r'),
                    Some('t') => s.push('\t'),
                    Some('u') => {
                        let high = self.hex4()?;
                        let n = if (0xD800..=0xDBFF).contains(&high) {
                            self.expect('\\')?;
                            self.expect('u')?;
                            let lo = self.hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&lo) {
                                return Err(self.err("Unpaired surrogate"));
                            }
                            0x10000 + (((high as u32) - 0xD800) << 10) + ((lo as u32) - 0xDC00)
                        } else {
                            high as u32
                        };
                        s.push(
                            char::from_u32(n).ok_or_else(|| self.err("Invalid Unicode scalar"))?,
                        );
                    }
                    _ => return Err(self.err("Unknown string escape")),
                },
                Some(c) if c >= '\u{20}' => s.push(c),
                _ => return Err(self.err("Unterminated or invalid string")),
            }
            if s.len() > 256 * 1024 {
                return Err(self.err("JSON string too long"));
            }
        }
    }
}
pub fn stringify(v: &Value) -> String {
    fn q(s: &str, out: &mut String) {
        out.push('"');
        for ch in s.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if c < '\u{20}' => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('"')
    }
    fn emit(v: &Value, s: &mut String, depth: usize) {
        match v {
            Value::Null => s.push_str("null"),
            Value::Bool(b) => s.push_str(if *b { "true" } else { "false" }),
            Value::Int(i) => s.push_str(&i.to_string()),
            Value::Str(x) => q(x, s),
            Value::Arr(a) => {
                s.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        s.push(',')
                    }
                    s.push('\n');
                    s.push_str(&"  ".repeat(depth + 1));
                    emit(v, s, depth + 1)
                }
                if !a.is_empty() {
                    s.push('\n');
                    s.push_str(&"  ".repeat(depth))
                }
                s.push(']')
            }
            Value::Obj(a) => {
                s.push('{');
                for (i, (k, v)) in a.iter().enumerate() {
                    if i > 0 {
                        s.push(',')
                    }
                    s.push('\n');
                    s.push_str(&"  ".repeat(depth + 1));
                    q(k, s);
                    s.push_str(": ");
                    emit(v, s, depth + 1)
                }
                if !a.is_empty() {
                    s.push('\n');
                    s.push_str(&"  ".repeat(depth))
                }
                s.push('}')
            }
        }
    }
    let mut s = String::new();
    emit(v, &mut s, 0);
    s.push('\n');
    s
}
impl Value {
    pub fn obj(self) -> Result<BTreeMap<String, Value>, String> {
        if let Self::Obj(v) = self {
            Ok(v)
        } else {
            Err("Expected JSON object".into())
        }
    }
    pub fn arr(self) -> Result<Vec<Value>, String> {
        if let Self::Arr(v) = self {
            Ok(v)
        } else {
            Err("Expected JSON array".into())
        }
    }
    pub fn string(self) -> Result<String, String> {
        if let Self::Str(v) = self {
            Ok(v)
        } else {
            Err("Expected JSON string".into())
        }
    }
    pub fn int(self) -> Result<i64, String> {
        if let Self::Int(v) = self {
            Ok(v)
        } else {
            Err("Expected JSON integer".into())
        }
    }
}
