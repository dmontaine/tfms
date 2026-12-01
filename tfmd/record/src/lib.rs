// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The canonical JSON form of a record: one line, `{"id":<string>,"fields":<fields>}`, with
//! fields, values and subvalues always nested. One record gives exactly one line, and the line
//! gives the record back exactly.

use std::fmt;

pub mod enc;

/// Text mark: lines inside a subvalue (not a level; it stays in the text).
pub const TEXT_MARK: u8 = 0x1A;
/// Item mark (not a level; it stays in the text).
pub const ITEM_MARK: u8 = 0x1C;
pub const FIELD_MARK: u8 = 0x1D;
pub const VALUE_MARK: u8 = 0x1E;
pub const SUBVALUE_MARK: u8 = 0x1F;

/// True for the bytes tfmd uses as marks, 0x1A to 0x1F.
pub fn is_mark(b: u8) -> bool {
    (0x1A..=0x1F).contains(&b)
}

/// A record: its id and its data (UTF-8 text with the marks as separators).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub id: Vec<u8>,
    pub data: Vec<u8>,
}

fn push_byte(out: &mut Vec<u8>, b: u8) {
    match b {
        b'"' => out.extend_from_slice(b"\\\""),
        b'\\' => out.extend_from_slice(b"\\\\"),
        0x00..=0x1F | 0x7F => out.extend_from_slice(format!("\\u{:04x}", b).as_bytes()),
        _ => out.push(b),
    }
}

/// The JSON string of `bytes`, quotes included.
fn push_string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.push(b'"');
    for &b in bytes {
        push_byte(out, b);
    }
    out.push(b'"');
}

/// The canonical line for a record, ending in a newline.
pub fn encode_line(id: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + id.len() + data.len() * 2);
    out.extend_from_slice(b"{\"id\":");
    push_string(&mut out, id);
    out.extend_from_slice(b",\"fields\":[[[\"");
    for &b in data {
        match b {
            FIELD_MARK => out.extend_from_slice(b"\"]],[[\""),
            VALUE_MARK => out.extend_from_slice(b"\"],[\""),
            SUBVALUE_MARK => out.extend_from_slice(b"\",\""),
            _ => push_byte(&mut out, b),
        }
    }
    out.extend_from_slice(b"\"]]]}\n");
    out
}

#[derive(Debug, PartialEq, Eq)]
pub struct DecodeError {
    /// Byte position in the line where it went wrong.
    pub at: usize,
    pub what: &'static str,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not canonical at byte {}: {}", self.at + 1, self.what)
    }
}

impl std::error::Error for DecodeError {}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn err<T>(&self, what: &'static str) -> Result<T, DecodeError> {
        Err(DecodeError { at: self.i, what })
    }

    fn expect(&mut self, lit: &[u8]) -> Result<(), DecodeError> {
        if self.s[self.i..].starts_with(lit) {
            self.i += lit.len();
            Ok(())
        } else {
            self.err("unexpected text")
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    /// A JSON string in canonical form; its bytes without any of the three level marks.
    fn string(&mut self) -> Result<Vec<u8>, DecodeError> {
        self.expect(b"\"")?;
        let mut out = Vec::new();
        loop {
            let Some(b) = self.peek() else { return self.err("string not closed") };
            self.i += 1;
            match b {
                b'"' => break,
                b'\\' => {
                    let Some(e) = self.peek() else { return self.err("string not closed") };
                    self.i += 1;
                    match e {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'u' => {
                            let hex = self.s.get(self.i..self.i + 4);
                            let Some(hex) = hex else { return self.err("short \\u escape") };
                            if &hex[..2] != b"00" {
                                return self.err("\\u escape not used by the canonical form");
                            }
                            let ok = |c: u8| c.is_ascii_digit() || (b'a'..=b'f').contains(&c);
                            if !ok(hex[2]) || !ok(hex[3]) {
                                return self.err("\\u escape needs lower-case hex digits");
                            }
                            let v = u8::from_str_radix(std::str::from_utf8(&hex[2..]).unwrap_or("zz"), 16)
                                .map_err(|_| DecodeError { at: self.i, what: "bad \\u escape" })?;
                            if !(v < 0x20 || v == 0x7F) {
                                return self.err("\\u escape not used by the canonical form");
                            }
                            self.i += 4;
                            out.push(v);
                        }
                        _ => return self.err("escape not used by the canonical form"),
                    }
                }
                0x00..=0x1F | 0x7F => return self.err("control character must be escaped"),
                _ => out.push(b),
            }
        }
        if std::str::from_utf8(&out).is_err() {
            return self.err("string is not valid UTF-8");
        }
        if out.iter().any(|&b| matches!(b, FIELD_MARK | VALUE_MARK | SUBVALUE_MARK)) {
            return self.err("string holds a field, value or subvalue mark");
        }
        Ok(out)
    }

    /// A non-empty array of items separated by commas; `item` parses one.
    fn array<T>(&mut self, mut item: impl FnMut(&mut Self) -> Result<T, DecodeError>) -> Result<Vec<T>, DecodeError> {
        self.expect(b"[")?;
        let mut v = vec![item(self)?];
        while self.peek() == Some(b',') {
            self.i += 1;
            v.push(item(self)?);
        }
        self.expect(b"]")?;
        Ok(v)
    }
}

/// Parse a canonical line (a final newline is allowed). Anything that is not exactly what
/// `encode_line` would produce for some record is refused.
pub fn decode_line(line: &[u8]) -> Result<Record, DecodeError> {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let mut p = Parser { s: line, i: 0 };
    p.expect(b"{\"id\":")?;
    let id = p.string()?;
    p.expect(b",\"fields\":")?;
    let fields = p.array(|p| p.array(|p| p.array(|p| p.string())))?;
    p.expect(b"}")?;
    if p.i != line.len() {
        return p.err("text after the record");
    }
    let mut data = Vec::new();
    for (fi, field) in fields.iter().enumerate() {
        if fi > 0 {
            data.push(FIELD_MARK);
        }
        for (vi, value) in field.iter().enumerate() {
            if vi > 0 {
                data.push(VALUE_MARK);
            }
            for (si, sub) in value.iter().enumerate() {
                if si > 0 {
                    data.push(SUBVALUE_MARK);
                }
                data.extend_from_slice(sub);
            }
        }
    }
    Ok(Record { id, data })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(id: &str, data: &[u8]) -> String {
        String::from_utf8(encode_line(id.as_bytes(), data)).unwrap()
    }

    #[test]
    fn plain_example() {
        let d = b"Alpha\x1db1\x1eb2\x1eb3\x1dc1\x1fc2\x1ec3";
        assert_eq!(
            enc("p1", d),
            "{\"id\":\"p1\",\"fields\":[[[\"Alpha\"]],[[\"b1\"],[\"b2\"],[\"b3\"]],[[\"c1\",\"c2\"],[\"c3\"]]]}\n"
        );
    }

    #[test]
    fn table_rows() {
        assert_eq!(enc("x", b""), "{\"id\":\"x\",\"fields\":[[[\"\"]]]}\n");
        assert_eq!(enc("x", b"\x1d\x1d"), "{\"id\":\"x\",\"fields\":[[[\"\"]],[[\"\"]],[[\"\"]]]}\n");
        assert_eq!(enc("x", b"a\x1e"), "{\"id\":\"x\",\"fields\":[[[\"a\"],[\"\"]]]}\n");
        assert_eq!(enc("x", b"\x1e\x1f"), "{\"id\":\"x\",\"fields\":[[[\"\"],[\"\",\"\"]]]}\n");
        assert_eq!(enc("x", b"t\x1am"), "{\"id\":\"x\",\"fields\":[[[\"t\\u001am\"]]]}\n");
        assert_eq!(enc("x", b"a\x1cb"), "{\"id\":\"x\",\"fields\":[[[\"a\\u001cb\"]]]}\n");
    }

    #[test]
    fn escapes() {
        assert_eq!(enc("a\"b\\c", b"\t\x7f\x00"), "{\"id\":\"a\\\"b\\\\c\",\"fields\":[[[\"\\u0009\\u007f\\u0000\"]]]}\n");
        assert_eq!(enc("caf\u{e9}", "\u{20ac}".as_bytes()), "{\"id\":\"caf\u{e9}\",\"fields\":[[[\"\u{20ac}\"]]]}\n");
    }

    #[test]
    fn round_trip() {
        let cases: Vec<(&[u8], Vec<u8>)> = vec![
            (b"id", b"".to_vec()),
            (b"a b", b"x\x1dy\x1ez\x1fw\x1d\x1d\x1e\x1e\x1f\x1f".to_vec()),
            (b"q", "h\u{e9}llo \"q\" \\ \u{1F600}\x1a\x1c\x00\x7f\r\n".as_bytes().to_vec()),
        ];
        for (id, data) in cases {
            let line = encode_line(id, &data);
            let r = decode_line(&line).unwrap();
            assert_eq!(r.id, id);
            assert_eq!(r.data, data);
            assert_eq!(encode_line(&r.id, &r.data), line);
        }
    }

    #[test]
    fn refuses_non_canonical() {
        let bad = [
            "{\"id\":\"a\",\"fields\":[]}",
            "{\"id\":\"a\",\"fields\":[[]]}",
            "{\"id\":\"a\",\"fields\":[[[]]]}",
            "{\"fields\":[[[\"\"]]],\"id\":\"a\"}",
            "{\"id\":\"a\", \"fields\":[[[\"\"]]]}",
            "{\"id\":\"a\",\"fields\":[[[\"\\n\"]]]}",
            "{\"id\":\"a\",\"fields\":[[[\"\\u001D\"]]]}",
            "{\"id\":\"a\",\"fields\":[[[\"\\u001d\"]]]}",
            "{\"id\":\"a\",\"fields\":[[[\"\\u00e9\"]]]}",
            "{\"id\":\"a\",\"fields\":[[[\"\\/\"]]]}",
            "{\"id\":\"a\",\"fields\":[[[\"\t\"]]]}",
            "{\"id\":\"a\",\"fields\":[[[\"\"]]]} ",
        ];
        for b in bad {
            assert!(decode_line(b.as_bytes()).is_err(), "{}", b);
        }
        assert!(decode_line(b"{\"id\":\"\xff\",\"fields\":[[[\"\"]]]}").is_err());
    }
}
