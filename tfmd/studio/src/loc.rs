// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! JSON with positions: every value and every key remembers where it began in the text, so a
//! diagnostic can say line and column.  Duplicate keys are a syntax error here (the plain parser
//! would keep one and hide the other).

use text::json::Json;

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Byte offset of the first character of the value.
    pub at: usize,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<Node>),
    Obj(Vec<Member>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub key: String,
    /// Byte offset of the key's opening quote.
    pub key_at: usize,
    pub value: Node,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    pub at: usize,
    pub code: &'static str,
    pub message: String,
}

const MAX_DEPTH: usize = 64;

impl Node {
    pub fn get(&self, key: &str) -> Option<&Node> {
        match &self.kind {
            Kind::Obj(ms) => ms.iter().find(|m| m.key == key).map(|m| &m.value),
            _ => None,
        }
    }

    pub fn member(&self, key: &str) -> Option<&Member> {
        match &self.kind {
            Kind::Obj(ms) => ms.iter().find(|m| m.key == key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match &self.kind {
            Kind::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_arr(&self) -> Option<&[Node]> {
        match &self.kind {
            Kind::Arr(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match &self.kind {
            Kind::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match &self.kind {
            Kind::Null => "null",
            Kind::Bool(_) => "boolean",
            Kind::Num(_) => "number",
            Kind::Str(_) => "string",
            Kind::Arr(_) => "array",
            Kind::Obj(_) => "object",
        }
    }

    /// The plain JSON value (positions dropped).
    pub fn to_json(&self) -> Json {
        match &self.kind {
            Kind::Null => Json::Null,
            Kind::Bool(b) => Json::Bool(*b),
            Kind::Num(n) => Json::Num(n.clone()),
            Kind::Str(s) => Json::Str(s.clone()),
            Kind::Arr(a) => Json::Arr(a.iter().map(Node::to_json).collect()),
            Kind::Obj(m) => Json::Obj(m.iter().map(|x| (x.key.clone(), x.value.to_json())).collect()),
        }
    }
}

struct P<'a> {
    s: &'a [u8],
    text: &'a str,
    i: usize,
}

fn err<T>(at: usize, code: &'static str, m: impl Into<String>) -> Result<T, SyntaxError> {
    Err(SyntaxError { at, code, message: m.into() })
}

pub fn parse(text: &str) -> Result<Node, SyntaxError> {
    let mut p = P { s: text.as_bytes(), text, i: 0 };
    // a byte order mark is not part of the JSON
    if p.s.starts_with(&[0xEF, 0xBB, 0xBF]) {
        p.i = 3;
    }
    p.ws();
    let n = p.value(0)?;
    p.ws();
    if p.i < p.s.len() {
        return err(p.i, "format.syntax", "there is more text after the JSON value");
    }
    Ok(n)
}

impl P<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn value(&mut self, depth: usize) -> Result<Node, SyntaxError> {
        if depth > MAX_DEPTH {
            return err(self.i, "format.syntax", format!("the JSON is nested more than {} deep", MAX_DEPTH));
        }
        let at = self.i;
        match self.peek() {
            None => err(self.i, "format.syntax", "the JSON ends where a value was expected"),
            Some(b'{') => {
                self.i += 1;
                let mut ms: Vec<Member> = Vec::new();
                self.ws();
                if self.peek() == Some(b'}') {
                    self.i += 1;
                    return Ok(Node { at, kind: Kind::Obj(ms) });
                }
                loop {
                    self.ws();
                    let key_at = self.i;
                    if self.peek() != Some(b'"') {
                        return err(self.i, "format.syntax", "a member name (a string in double quotes) was expected");
                    }
                    let key = self.string()?;
                    self.ws();
                    if self.peek() != Some(b':') {
                        return err(self.i, "format.syntax", "a colon was expected after the member name");
                    }
                    self.i += 1;
                    self.ws();
                    let value = self.value(depth + 1)?;
                    if ms.iter().any(|m| m.key == key) {
                        return err(key_at, "format.duplicate_key", format!("the key {:?} is given twice in this object", key));
                    }
                    ms.push(Member { key, key_at, value });
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(Node { at, kind: Kind::Obj(ms) });
                        }
                        _ => return err(self.i, "format.syntax", "a comma or a closing brace was expected"),
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.peek() == Some(b']') {
                    self.i += 1;
                    return Ok(Node { at, kind: Kind::Arr(items) });
                }
                loop {
                    self.ws();
                    items.push(self.value(depth + 1)?);
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(Node { at, kind: Kind::Arr(items) });
                        }
                        _ => return err(self.i, "format.syntax", "a comma or a closing bracket was expected"),
                    }
                }
            }
            Some(b'"') => {
                let s = self.string()?;
                Ok(Node { at, kind: Kind::Str(s) })
            }
            Some(b't') if self.s[self.i..].starts_with(b"true") => {
                self.i += 4;
                Ok(Node { at, kind: Kind::Bool(true) })
            }
            Some(b'f') if self.s[self.i..].starts_with(b"false") => {
                self.i += 5;
                Ok(Node { at, kind: Kind::Bool(false) })
            }
            Some(b'n') if self.s[self.i..].starts_with(b"null") => {
                self.i += 4;
                Ok(Node { at, kind: Kind::Null })
            }
            Some(b'-') | Some(b'0'..=b'9') => self.number(),
            Some(c) => err(self.i, "format.syntax", format!("unexpected character {:?}", c as char)),
        }
    }

    fn number(&mut self) -> Result<Node, SyntaxError> {
        let at = self.i;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        match self.peek() {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.i += 1;
                }
            }
            _ => return err(self.i, "format.syntax", "a digit was expected in the number"),
        }
        if self.peek() == Some(b'.') {
            self.i += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return err(self.i, "format.syntax", "a digit was expected after the decimal point");
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            self.i += 1;
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.i += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return err(self.i, "format.syntax", "a digit was expected in the exponent");
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        Ok(Node { at, kind: Kind::Num(self.text[at..self.i].to_string()) })
    }

    fn hex4(&mut self) -> Result<u32, SyntaxError> {
        if self.i + 4 > self.s.len() {
            return err(self.i, "format.syntax", "a \\u escape needs four hex digits");
        }
        let h = &self.text[self.i..self.i + 4];
        let v = u32::from_str_radix(h, 16).map_err(|_| SyntaxError { at: self.i, code: "format.syntax", message: "a \\u escape needs four hex digits".into() })?;
        self.i += 4;
        Ok(v)
    }

    fn string(&mut self) -> Result<String, SyntaxError> {
        self.i += 1; // the opening quote
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else { return err(self.i, "format.syntax", "the string is not closed") };
            match c {
                b'"' => {
                    self.i += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.i += 1;
                    let Some(e) = self.peek() else { return err(self.i, "format.syntax", "the string is not closed") };
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            let cp = if (0xD800..0xDC00).contains(&hi) {
                                if self.s[self.i..].starts_with(b"\\u") {
                                    self.i += 2;
                                    let lo = self.hex4()?;
                                    if !(0xDC00..0xE000).contains(&lo) {
                                        return err(self.i, "format.syntax", "a high surrogate must be followed by a low one");
                                    }
                                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                                } else {
                                    return err(self.i, "format.syntax", "a high surrogate must be followed by a low one");
                                }
                            } else if (0xDC00..0xE000).contains(&hi) {
                                return err(self.i, "format.syntax", "a low surrogate without its high one");
                            } else {
                                hi
                            };
                            out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                        }
                        _ => return err(self.i - 1, "format.syntax", "an unknown escape in the string"),
                    }
                }
                0..=0x1f => return err(self.i, "format.syntax", "a control character must be escaped in a string"),
                _ => {
                    // copy one UTF-8 character
                    let rest = &self.text[self.i..];
                    let ch = rest.chars().next().unwrap_or('\u{fffd}');
                    out.push(ch);
                    self.i += ch.len_utf8();
                }
            }
        }
    }
}

/// The 1-based line and column (in characters) of a byte offset.
pub fn line_col(text: &str, at: usize) -> (u32, u32) {
    let at = at.min(text.len());
    let mut line = 1u32;
    let mut col = 1u32;
    for (i, ch) in text.char_indices() {
        if i >= at {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}
