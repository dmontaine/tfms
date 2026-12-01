// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Positions: byte offsets of the checker against LSP lines and UTF-16 code-unit columns, and the
//! file URIs the protocol names documents by.

use crate::rpc::{get, n, obj, as_i64};
use text::json::Json;

/// Byte offsets of the line starts of a text (a line ends at `\n`).
pub struct Lines {
    starts: Vec<usize>,
    len: usize,
}

impl Lines {
    pub fn new(text: &str) -> Lines {
        let mut starts = vec![0];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                starts.push(i + 1);
            }
        }
        Lines { starts, len: text.len() }
    }

    /// The (line, UTF-16 column) of a byte offset (clamped into the text and to a character start).
    pub fn position(&self, text: &str, off: usize) -> (u32, u32) {
        let off = floor_boundary(text, off.min(self.len));
        let line = self.starts.partition_point(|&s| s <= off) - 1;
        let col: usize = text[self.starts[line]..off].chars().map(|c| c.len_utf16()).sum();
        (line as u32, col as u32)
    }

    /// The byte offset of a (line, UTF-16 column); past the end of a line it is the end of the line, past the
    /// last line the end of the text.
    pub fn offset(&self, text: &str, line: u32, col: u32) -> usize {
        let line = line as usize;
        if line >= self.starts.len() {
            return self.len;
        }
        let start = self.starts[line];
        let end = if line + 1 < self.starts.len() { self.starts[line + 1] - 1 } else { self.len };
        let end = if end > start && text.as_bytes().get(end - 1) == Some(&b'\r') && line + 1 < self.starts.len() { end - 1 } else { end };
        let mut units = 0u32;
        for (i, c) in text[start..end].char_indices() {
            if units >= col {
                return start + i;
            }
            units += c.len_utf16() as u32;
        }
        end
    }

    /// The LSP range of a byte range.
    pub fn range(&self, text: &str, start: usize, end: usize) -> Json {
        let (sl, sc) = self.position(text, start);
        let (el, ec) = self.position(text, end.max(start));
        range_json(sl, sc, el, ec)
    }
}

pub fn range_json(sl: u32, sc: u32, el: u32, ec: u32) -> Json {
    obj(vec![
        ("start", obj(vec![("line", n(sl as i64)), ("character", n(sc as i64))])),
        ("end", obj(vec![("line", n(el as i64)), ("character", n(ec as i64))])),
    ])
}

/// `{line, character}` from a JSON position.
pub fn read_position(p: &Json) -> Option<(u32, u32)> {
    let l = as_i64(get(p, "line")?)?;
    let c = as_i64(get(p, "character")?)?;
    if l < 0 || c < 0 {
        return None;
    }
    Some((l.min(u32::MAX as i64) as u32, c.min(u32::MAX as i64) as u32))
}

/// The largest character boundary at or below `off`.
pub fn floor_boundary(text: &str, mut off: usize) -> usize {
    off = off.min(text.len());
    while off > 0 && !text.is_char_boundary(off) {
        off -= 1;
    }
    off
}

// ---- URIs ----------------------------------------------------------------------------------------------------

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// The file path a `file:` URI names (None for any other scheme).
pub fn uri_to_path(uri: &str) -> Option<std::path::PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // an authority (`localhost`) before the first slash is dropped
    let rest = match rest.find('/') {
        Some(i) => &rest[i..],
        None => return None,
    };
    let b = rest.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    let mut s = String::from_utf8_lossy(&out).to_string();
    // `/C:/dir` on Windows
    let sb = s.as_bytes();
    if sb.len() >= 3 && sb[0] == b'/' && sb[1].is_ascii_alphabetic() && sb[2] == b':' {
        s.remove(0);
    }
    Some(std::path::PathBuf::from(s))
}

/// Is `path` inside `dir`?
pub fn within(path: &std::path::Path, dir: &std::path::Path) -> bool {
    path.starts_with(dir)
}
