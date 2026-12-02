// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Reading an SD hashed file and turning each record into a WebMV record: the part shared by
//! `wmv conv` and `wmv dump --sd`.

use dh::header::Header;
use dh::order::Order;
use dh::read::{self, shown, LoadError};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// How bytes 0x80-0xFA of the source are to be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Latin1,
}

/// A record that was left out, with the source id and the reason.
#[derive(Debug, PartialEq, Eq)]
pub struct Skip {
    pub id: Vec<u8>,
    pub reason: String,
}

#[derive(Debug)]
pub struct Imported {
    pub source: Header,
    /// Converted records (id, data), sorted by id.
    pub records: Vec<(Vec<u8>, Vec<u8>)>,
    /// Skipped records, ordered by source id.
    pub skips: Vec<Skip>,
    /// Records read from the source.
    pub read: usize,
    /// Written records whose compiled I-type code was cut off.
    pub dropped_code: usize,
}

impl Imported {
    /// Groups of two or more converted ids that are the same id once written in NFC form. WebMV
    /// keeps ids in NFC form and finds a record by either spelling, so writing such ids would
    /// leave ONE record: each later write replaces the one before. Each group is in id order
    /// (the order the records are written in); groups are in the order of their NFC form.
    pub fn nfc_groups(&self) -> Vec<Vec<Vec<u8>>> {
        let mut by_nfc: std::collections::BTreeMap<String, Vec<Vec<u8>>> = std::collections::BTreeMap::new();
        for (id, _) in &self.records {
            if id.is_ascii() {
                continue;
            }
            if let Ok(s) = std::str::from_utf8(id) {
                by_nfc.entry(text::normalize::nfc(s)).or_default().push(id.clone());
            }
        }
        by_nfc.into_values().filter(|g| g.len() > 1).collect()
    }

    /// Merges what `nfc_groups` found, as writing would: the record of the last id of each group
    /// is the one that stays. Returns how many records were left out.
    pub fn merge_nfc(&mut self) -> usize {
        let mut gone: Vec<Vec<u8>> = Vec::new();
        for g in self.nfc_groups() {
            gone.extend(g[..g.len() - 1].iter().cloned());
        }
        self.records.retain(|(id, _)| !gone.contains(id));
        gone.len()
    }
}

/// An id as ASCII, non-ASCII characters as `\u{hex}`, so two spellings of one look can be told apart.
pub fn spelled(id: &[u8]) -> String {
    let mut out = String::new();
    for c in String::from_utf8_lossy(id).chars() {
        if c.is_ascii() && !c.is_ascii_control() {
            out.push(c);
        } else {
            out.push_str(&format!("\\u{{{:x}}}", c as u32));
        }
    }
    out
}

/// `<a><b><c>` as bytes.
pub fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn is_sd_mark(b: u8) -> bool {
    b >= 0xFB
}

/// The WebMV mark for an SD mark byte.
fn map_mark(b: u8) -> u8 {
    match b {
        0xFF => 0x1C,
        0xFE => 0x1D,
        0xFD => 0x1E,
        0xFC => 0x1F,
        0xFB => 0x1A,
        _ => b,
    }
}

/// Object code starts with 0x64 (little-endian) or 0x65 (big-endian).
fn code_order(b: u8) -> Option<Order> {
    match b {
        0x64 => Some(Order::Little),
        0x65 => Some(Order::Big),
        _ => None,
    }
}

/// A whole record that is a compiled program.
pub fn is_program(data: &[u8]) -> bool {
    if data.len() < 36 {
        return false;
    }
    let Some(o) = code_order(data[0]) else { return false };
    i64::from(o.u32(data, 24)) == data.len() as i64 && o.u16(data, 28) & 0x0100 == 0
}

/// The bytes after the 15th field mark of a compiled dictionary item, if it is one:
/// the code header says so (magic, size equal to what is left, expression flag).
fn compiled_tail(data: &[u8]) -> Option<usize> {
    if !b"IiAaSsCc".contains(data.first()?) {
        return None;
    }
    let mut marks = data.iter().enumerate().filter(|(_, &b)| b == 0xFE).map(|(i, _)| i).skip(14);
    let p15 = marks.next()?;
    let rest = &data[p15 + 1..];
    if rest.len() < 30 {
        return None;
    }
    let o = code_order(rest[0])?;
    let size = i64::from(o.u32(rest, 24));
    if size == rest.len() as i64 && o.u16(rest, 28) & 0x0100 != 0 {
        Some(p15)
    } else {
        None
    }
}

/// A compiled item cut to its fields 1 to 14, trailing field marks removed.
fn cut_to_fields(data: &[u8]) -> Vec<u8> {
    let p14 = data.iter().enumerate().filter(|(_, &b)| b == 0xFE).map(|(i, _)| i).nth(13).unwrap_or(data.len());
    let mut end = p14;
    while end > 0 && data[end - 1] == 0xFE {
        end -= 1;
    }
    data[..end].to_vec()
}

/// Text conversion (5.2) of bytes whose marks are already replaced. Err is the 1-based
/// position of the first invalid byte.
fn to_utf8(bytes: &[u8], enc: Encoding) -> Result<Vec<u8>, usize> {
    match enc {
        Encoding::Utf8 => match std::str::from_utf8(bytes) {
            Ok(_) => Ok(bytes.to_vec()),
            Err(e) => Err(e.valid_up_to() + 1),
        },
        Encoding::Latin1 => {
            let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 4);
            for &b in bytes {
                if b < 0x80 {
                    out.push(b);
                } else {
                    out.push(0xC0 | (b >> 6));
                    out.push(0x80 | (b & 0x3F));
                }
            }
            Ok(out)
        }
    }
}

/// Convert one record. Err is the reason it is skipped; Ok carries the new id, data and
/// whether compiled code was cut.
fn convert(id: &[u8], data: &[u8], enc: Encoding) -> Result<(Vec<u8>, Vec<u8>, bool), String> {
    if id.iter().any(|&b| is_sd_mark(b) || b == 0) {
        return Err("the id holds a mark or a NUL byte".to_string());
    }
    if let Some(b) = id.iter().find(|&&b| record::is_mark(b)) {
        return Err(format!("the id holds byte 0x{:02x}, which WebMV uses as a mark", b));
    }
    let (data, cut) = match compiled_tail(data) {
        Some(_) => (cut_to_fields(data), true),
        None => (data.to_vec(), false),
    };
    if let Some(b) = data.iter().find(|&&b| record::is_mark(b)) {
        return Err(format!("the record holds byte 0x{:02x}, which WebMV uses as a mark", b));
    }
    let marked: Vec<u8> = data.iter().map(|&b| map_mark(b)).collect();
    let new_id = to_utf8(id, enc).map_err(|n| format!("the id is not valid UTF-8 (byte {})", n))?;
    let new_data = to_utf8(&marked, enc).map_err(|n| format!("the record is not valid UTF-8 (byte {})", n))?;
    if new_id.len() > 255 {
        return Err("the converted id is longer than 255 bytes".to_string());
    }
    // the one id rule (no control character, no leading or trailing space ...): the record is skipped and named, as any other
    // record WebMV cannot take, so no id enters a database that `db check-ids` would then report
    if let Err(why) = catalog::idrule::check_bytes(&new_id) {
        return Err(format!("the id breaks the id rule: {}", why));
    }
    Ok((new_id, new_data, cut))
}

/// Read the SD file at `path` and convert every record. Err is the message line (without
/// a newline) to print on standard error; the exit status is 2.
pub fn import(path: &OsStr, enc: Encoding) -> Result<Imported, Vec<u8>> {
    let p = path.as_bytes();
    let loaded = match read::load(Path::new(path)) {
        Ok(l) => l,
        Err(LoadError::Cannot { sub, reason }) => {
            return Err(cat(&[b"cannot open ", p, b"/", sub.as_bytes(), b": ", reason.as_bytes()]));
        }
        Err(LoadError::HalfConverted) => {
            return Err(cat(&[p, b" was left half-converted by an old converter and cannot be read"]));
        }
        Err(LoadError::Version(n)) => {
            return Err(cat(&[p, format!(" has file version {}, which WebMV cannot read", n).as_bytes()]));
        }
        Err(LoadError::HashType(n)) => {
            return Err(cat(&[p, format!(" uses hash type {}, which WebMV cannot read", n).as_bytes()]));
        }
        Err(LoadError::Damaged(d)) => {
            return Err(cat(&[p, b" is damaged, nothing was converted: ", d.as_bytes()]));
        }
        Err(_) => return Err(cat(&[p, b" is not an SD hashed file"])),
    };
    let first_program = loaded.entries.iter().filter(|e| is_program(&e.data)).map(|e| &e.id).min();
    if let Some(id) = first_program {
        return Err(cat(&[
            p,
            b" holds compiled programs (record ",
            shown(id).as_bytes(),
            b"): recompile them from their source in WebMV; nothing was converted",
        ]));
    }
    let read = loaded.entries.len();
    let mut records = Vec::new();
    let mut skips = Vec::new();
    let mut dropped_code = 0;
    for e in &loaded.entries {
        match convert(&e.id, &e.data, enc) {
            Ok((id, data, cut)) => {
                records.push((id, data));
                dropped_code += usize::from(cut);
            }
            Err(reason) => skips.push(Skip { id: e.id.clone(), reason }),
        }
    }
    records.sort();
    skips.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(Imported { source: loaded.header, records, skips, read, dropped_code })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_map() {
        let (id, d, cut) = convert(b"a", &[b'x', 0xFE, b'y', 0xFD, 0xFC, 0xFF, 0xFB], Encoding::Utf8).unwrap();
        assert_eq!(id, b"a");
        assert_eq!(d, b"x\x1dy\x1e\x1f\x1c\x1a");
        assert!(!cut);
    }

    #[test]
    fn skip_reasons() {
        assert_eq!(convert(b"a\xfe", b"", Encoding::Utf8).unwrap_err(), "the id holds a mark or a NUL byte");
        assert_eq!(
            convert(b"a\x1a", b"", Encoding::Utf8).unwrap_err(),
            "the id holds byte 0x1a, which WebMV uses as a mark"
        );
        assert_eq!(
            convert(b"a", b"ab\x1f", Encoding::Utf8).unwrap_err(),
            "the record holds byte 0x1f, which WebMV uses as a mark"
        );
        assert_eq!(convert(b"caf\xe9", b"", Encoding::Utf8).unwrap_err(), "the id is not valid UTF-8 (byte 4)");
        assert_eq!(convert(b"a", b"x\xe9", Encoding::Utf8).unwrap_err(), "the record is not valid UTF-8 (byte 2)");
    }

    #[test]
    fn latin1_widens() {
        let (_, d, _) = convert(b"a", b"\xe9\xfa", Encoding::Latin1).unwrap();
        assert_eq!(d, "\u{e9}\u{fa}".as_bytes());
    }

    #[test]
    fn compiled_item_is_cut() {
        let mut item = b"I".to_vec();
        for _ in 0..14 {
            item.push(0xFE);
        }
        // field 15 empty, then 36 bytes of code
        item.push(0xFE);
        let mut code = vec![0u8; 36];
        code[0] = 0x64;
        code[24] = 36;
        code[28] = 0;
        code[29] = 0x01;
        item.extend_from_slice(&code);
        let (_, d, cut) = convert(b"A", &item, Encoding::Utf8).unwrap();
        assert!(cut);
        assert_eq!(d, b"I");
    }

    #[test]
    fn program_test() {
        let mut p = vec![0u8; 40];
        p[0] = 0x64;
        p[24] = 40;
        assert!(is_program(&p));
        p[29] = 0x01;
        assert!(!is_program(&p));
    }
}
