// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! JSON (RFC 8259) and its mapping to dynamic arrays (design section 7).
//!
//! Two mappings:
//! * the **canonical fields form** of `conv` spec section 8: three nested levels, always, and
//!   byte-deterministic - [`to_json_fields`] / [`from_json_fields`] (lossless, strict);
//! * the **loose mapping** [`json_to_array`]: any JSON text up to three levels deep becomes a
//!   dynamic array (array = fields, array in array = values, one deeper = subvalues).  Objects
//!   are refused (loud).

use crate::error::{Error, Result};
use crate::{FM, SM, VM};

const MAX_DEPTH: usize = limits::JSON_DEPTH;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// The number exactly as written (validated, never converted).
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

fn jerr<T>(m: impl Into<String>) -> Result<T> {
    Err(Error::Json(m.into()))
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> P<'a> {
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }
    fn lit(&mut self, w: &str) -> bool {
        if self.b[self.i..].starts_with(w.as_bytes()) {
            self.i += w.len();
            true
        } else {
            false
        }
    }
    fn value(&mut self, depth: usize) -> Result<Json> {
        if depth > MAX_DEPTH {
            return jerr("nesting too deep");
        }
        self.ws();
        let Some(&c) = self.b.get(self.i) else { return jerr("unexpected end") };
        match c {
            b'n' if self.lit("null") => Ok(Json::Null),
            b't' if self.lit("true") => Ok(Json::Bool(true)),
            b'f' if self.lit("false") => Ok(Json::Bool(false)),
            b'"' => Ok(Json::Str(self.string()?)),
            b'[' => {
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Ok(Json::Arr(v));
                }
                loop {
                    v.push(self.value(depth + 1)?);
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(Json::Arr(v));
                        }
                        _ => return jerr(format!("expected , or ] at byte {}", self.i)),
                    }
                }
            }
            b'{' => {
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Ok(Json::Obj(v));
                }
                loop {
                    self.ws();
                    if self.b.get(self.i) != Some(&b'"') {
                        return jerr(format!("expected a key at byte {}", self.i));
                    }
                    let k = self.string()?;
                    self.ws();
                    if self.b.get(self.i) != Some(&b':') {
                        return jerr(format!("expected : at byte {}", self.i));
                    }
                    self.i += 1;
                    v.push((k, self.value(depth + 1)?));
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(Json::Obj(v));
                        }
                        _ => return jerr(format!("expected , or }} at byte {}", self.i)),
                    }
                }
            }
            b'-' | b'0'..=b'9' => self.number(),
            _ => jerr(format!("unexpected character at byte {}", self.i)),
        }
    }
    fn number(&mut self) -> Result<Json> {
        let st = self.i;
        let digits = |p: &mut P| {
            let s = p.i;
            while p.i < p.b.len() && p.b[p.i].is_ascii_digit() {
                p.i += 1;
            }
            p.i - s
        };
        if self.b[self.i] == b'-' {
            self.i += 1;
        }
        if self.b.get(self.i) == Some(&b'0') {
            self.i += 1;
        } else if digits(self) == 0 {
            return jerr(format!("bad number at byte {st}"));
        }
        if self.b.get(self.i) == Some(&b'.') {
            self.i += 1;
            if digits(self) == 0 {
                return jerr(format!("bad number at byte {st}"));
            }
        }
        if matches!(self.b.get(self.i), Some(b'e') | Some(b'E')) {
            self.i += 1;
            if matches!(self.b.get(self.i), Some(b'+') | Some(b'-')) {
                self.i += 1;
            }
            if digits(self) == 0 {
                return jerr(format!("bad number at byte {st}"));
            }
        }
        Ok(Json::Num(String::from_utf8_lossy(&self.b[st..self.i]).into_owned()))
    }
    fn hex4(&mut self) -> Result<u32> {
        let h = self.b.get(self.i..self.i + 4).and_then(|h| std::str::from_utf8(h).ok());
        let Some(v) = h.and_then(|h| u32::from_str_radix(h, 16).ok()) else {
            return jerr(format!("bad \\u escape at byte {}", self.i));
        };
        self.i += 4;
        Ok(v)
    }
    fn string(&mut self) -> Result<String> {
        self.i += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(&c) = self.b.get(self.i) else { return jerr("unterminated string") };
            self.i += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let Some(&e) = self.b.get(self.i) else { return jerr("unterminated string") };
                    self.i += 1;
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\x08',
                        b'f' => '\x0c',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            if (0xD800..0xDC00).contains(&hi) {
                                if !self.lit("\\u") {
                                    return jerr("lone surrogate");
                                }
                                let lo = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&lo) {
                                    return jerr("lone surrogate");
                                }
                                char::from_u32(0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00))
                                    .ok_or_else(|| Error::Json("bad surrogate pair".into()))?
                            } else if (0xDC00..0xE000).contains(&hi) {
                                return jerr("lone surrogate");
                            } else {
                                char::from_u32(hi).ok_or_else(|| Error::Json("bad \\u escape".into()))?
                            }
                        }
                        _ => return jerr(format!("bad escape at byte {}", self.i - 1)),
                    };
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                0..=0x1F => return jerr(format!("control character in a string at byte {}", self.i - 1)),
                c => out.push(c),
            }
        }
        String::from_utf8(out).map_err(|e| Error::InvalidUtf8 { offset: e.utf8_error().valid_up_to() })
    }
}

/// Parse a JSON text (the whole input must be one value).
pub fn parse(text: &str) -> Result<Json> {
    let mut p = P { b: text.as_bytes(), i: 0 };
    let v = p.value(0)?;
    p.ws();
    if p.i != p.b.len() {
        return jerr(format!("extra text at byte {}", p.i));
    }
    Ok(v)
}

/// Append `s` as a JSON string by the canonical rule (conv spec 8.2): `"` and `\` escaped,
/// 0x00-0x1F and 0x7F as `\u00xx` in lower case, everything else raw.
pub fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c as u32 == 0x7F => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

impl Json {
    /// Compact text, strings by the canonical escaping rule.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }
    fn write(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) => out.push_str(n),
            Json::Str(s) => write_string(out, s),
            Json::Arr(v) => {
                out.push('[');
                for (i, x) in v.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    x.write(out);
                }
                out.push(']');
            }
            Json::Obj(v) => {
                out.push('{');
                for (i, (k, x)) in v.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_string(out, k);
                    out.push(':');
                    x.write(out);
                }
                out.push('}');
            }
        }
    }
}

/// A dynamic array as the canonical `fields` JSON: `[[["a"]],[["b1"],["b2"]]]` - three levels
/// always, trailing empty elements kept.  Item and text marks stay in the strings as escapes.
pub fn to_json_fields(da: &str) -> String {
    let mut out = String::with_capacity(da.len() * 2 + 8);
    out.push('[');
    for (fi, f) in da.split(FM as char).enumerate() {
        if fi > 0 {
            out.push(',');
        }
        out.push('[');
        for (vi, v) in f.split(VM as char).enumerate() {
            if vi > 0 {
                out.push(',');
            }
            out.push('[');
            for (si, s) in v.split(SM as char).enumerate() {
                if si > 0 {
                    out.push(',');
                }
                write_string(&mut out, s);
            }
            out.push(']');
        }
        out.push(']');
    }
    out.push(']');
    out
}

/// The inverse of [`to_json_fields`].  A reader must refuse what is not canonical: anything but
/// non-empty arrays of non-empty arrays of non-empty arrays of strings, or a string holding a
/// field, value or subvalue mark.
pub fn from_json_fields(text: &str) -> Result<String> {
    let v = parse(text)?;
    let not = |m: &str| Err(Error::Json(format!("not canonical: {m}")));
    let Json::Arr(fields) = v else { return not("top level is not an array") };
    if fields.is_empty() {
        return not("empty array of fields");
    }
    let mut fs = Vec::new();
    for f in fields {
        let Json::Arr(values) = f else { return not("a field is not an array") };
        if values.is_empty() {
            return not("empty array of values");
        }
        let mut vs = Vec::new();
        for v in values {
            let Json::Arr(subs) = v else { return not("a value is not an array") };
            if subs.is_empty() {
                return not("empty array of subvalues");
            }
            let mut ss = Vec::new();
            for s in subs {
                let Json::Str(s) = s else { return not("a subvalue is not a string") };
                if s.bytes().any(|b| b == FM || b == VM || b == SM) {
                    return not("a string holds a field, value or subvalue mark");
                }
                ss.push(s);
            }
            vs.push(ss.join(&(SM as char).to_string()));
        }
        fs.push(vs.join(&(VM as char).to_string()));
    }
    Ok(fs.join(&(FM as char).to_string()))
}

fn scalar_text(j: &Json) -> Result<String> {
    Ok(match j {
        Json::Null => String::new(),
        Json::Bool(b) => (if *b { "1" } else { "0" }).to_string(),
        Json::Num(n) => n.clone(),
        Json::Str(s) => {
            if s.bytes().any(|b| b == FM || b == VM || b == SM) {
                return jerr("a string holds a field, value or subvalue mark");
            }
            s.clone()
        }
        _ => return jerr("internal: not a scalar"),
    })
}

/// Any JSON text as a dynamic array: a scalar is itself (null is empty, true / false are 1 / 0,
/// a number keeps its text); an array is fields, an array inside it values, one deeper
/// subvalues.  Objects and deeper nesting are errors.
pub fn json_to_array(text: &str) -> Result<String> {
    let j = parse(text)?;
    let Json::Arr(fields) = &j else {
        if matches!(j, Json::Obj(_)) {
            return jerr("objects are not mapped to dynamic arrays");
        }
        return scalar_text(&j);
    };
    let mut fs = Vec::new();
    for f in fields {
        match f {
            Json::Arr(values) => {
                let mut vs = Vec::new();
                for v in values {
                    match v {
                        Json::Arr(subs) => {
                            let mut ss = Vec::new();
                            for s in subs {
                                if matches!(s, Json::Arr(_) | Json::Obj(_)) {
                                    return jerr("nested deeper than three levels");
                                }
                                ss.push(scalar_text(s)?);
                            }
                            vs.push(ss.join(&(SM as char).to_string()));
                        }
                        Json::Obj(_) => return jerr("objects are not mapped to dynamic arrays"),
                        s => vs.push(scalar_text(s)?),
                    }
                }
                fs.push(vs.join(&(VM as char).to_string()));
            }
            Json::Obj(_) => return jerr("objects are not mapped to dynamic arrays"),
            s => fs.push(scalar_text(s)?),
        }
    }
    Ok(fs.join(&(FM as char).to_string()))
}

/// A dynamic array as JSON text, the canonical fields form.
pub fn array_to_json(da: &str) -> String {
    to_json_fields(da)
}
