// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Reading a whole SD hashed file in either byte order: every record, with all the structural
//! checks. Only `%0` and `%1` are opened, read-only. This is the importer's reader; tfmd itself
//! no longer writes or reads hashed files.

use crate::hash;
use crate::header::*;
use crate::order::Order;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

/// One record as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: Vec<u8>,
    pub data: Vec<u8>,
    /// The bytes the entry occupies in its block (a big record: its entry only).
    pub entry_size: u32,
}

#[derive(Debug)]
pub struct Loaded {
    pub header: Header,
    pub order: Order,
    pub entries: Vec<Entry>,
}

#[derive(Debug)]
pub enum LoadError {
    /// A subfile could not be opened or read: `%0` or `%1`, and the system's reason text.
    Cannot { sub: &'static str, reason: String },
    /// Too short, or not an SD magic number.
    NotSd,
    /// An SD primary subfile left by an interrupted conversion.
    HalfConverted,
    Version(u8),
    HashType(u8),
    Damaged(String),
}

/// The system's description of an error, without Rust's " (os error N)" suffix.
pub fn reason_text(e: &io::Error) -> String {
    let full = e.to_string();
    match full.rfind(" (os error") {
        Some(i) => full[..i].to_string(),
        None => full,
    }
}

fn read_sub(dir: &Path, name: &'static str) -> Result<Vec<u8>, LoadError> {
    let cannot = |e: io::Error| LoadError::Cannot { sub: name, reason: reason_text(&e) };
    let mut f = File::open(dir.join(name)).map_err(cannot)?;
    let mut v = Vec::new();
    f.read_to_end(&mut v).map_err(cannot)?;
    Ok(v)
}

fn damaged<T>(detail: impl Into<String>) -> Result<T, LoadError> {
    Err(LoadError::Damaged(detail.into()))
}

/// The id as shown in messages: printable ASCII as itself (`\` doubled), the rest `\xhh`.
pub fn shown(id: &[u8]) -> String {
    let mut s = String::new();
    for &b in id {
        match b {
            b'\\' => s.push_str("\\\\"),
            0x20..=0x7E => s.push(b as char),
            _ => s.push_str(&format!("\\x{:02x}", b)),
        }
    }
    s
}

struct Walker<'a> {
    p0: &'a [u8],
    p1: &'a [u8],
    o: Order,
    g: usize,
    h: usize,
    version: u8,
    seen: Vec<bool>,
}

impl<'a> Walker<'a> {
    /// Resolve a link to a block number, and mark the block as reached.
    fn take(&mut self, link: i32) -> Result<usize, LoadError> {
        let nblocks = self.seen.len() - 1;
        let n = if self.version >= 2 {
            if link < 1 {
                return damaged(format!("a link of {} where a block was needed", link));
            }
            link as usize
        } else {
            let off = i64::from(link);
            if off < self.h as i64 || (off - self.h as i64) % self.g as i64 != 0 {
                return damaged(format!("a link to offset {} that is not a block", link));
            }
            ((off - self.h as i64) / self.g as i64) as usize + 1
        };
        if n > nblocks {
            return damaged(format!("block {} is beyond the end of the overflow subfile", n));
        }
        if self.seen[n] {
            return damaged(format!("block {} is reached more than once", n));
        }
        self.seen[n] = true;
        Ok(n)
    }

    fn block(&self, n: usize) -> &'a [u8] {
        let at = self.h + (n - 1) * self.g;
        &self.p1[at..at + self.g]
    }

    fn big_record(&mut self, first: i32, id: &[u8]) -> Result<Vec<u8>, LoadError> {
        let chunk = self.g - 12;
        let mut n = self.take(first)?;
        let mut blk = self.block(n);
        if blk[6] != 1 {
            return damaged(format!("big record {} starts in a block that is not a big-record block", shown(id)));
        }
        let total = self.o.i32(blk, 8);
        if total < 0 {
            return damaged(format!("big record {} has a negative length", shown(id)));
        }
        let total = total as usize;
        let needed = total.div_ceil(chunk).max(1);
        let mut data = Vec::with_capacity(total);
        let mut remaining = total;
        for i in 0..needed {
            if blk[6] != 1 {
                return damaged(format!("big record {} continues in a block of the wrong type", shown(id)));
            }
            let share = remaining.min(chunk);
            let used = i64::from(self.o.i16(blk, 4));
            if used != 12 + share as i64 {
                return damaged(format!("big record {} has a block with the wrong used length", shown(id)));
            }
            data.extend_from_slice(&blk[12..12 + share]);
            remaining -= share;
            let next = self.o.i32(blk, 0);
            if i + 1 < needed {
                if next == 0 {
                    return damaged(format!("big record {} has too few blocks", shown(id)));
                }
                n = self.take(next)?;
                blk = self.block(n);
            } else if next != 0 {
                return damaged(format!("big record {} has too many blocks", shown(id)));
            }
        }
        Ok(data)
    }
}

/// True when the directory `dir` holds a `%0` whose first two bytes are an SD magic number
/// (any byte order, including the half-converted one). It reads only those two bytes.
pub fn looks_like_sd(dir: &Path) -> bool {
    let mut two = [0u8; 2];
    let ok = File::open(dir.join("%0")).and_then(|mut f| f.read_exact(&mut two)).is_ok();
    ok && matches!(two, [0x9A, 0x20] | [0x20, 0x9A] | [0x9D, 0x20] | [0x20, 0x9D])
}

/// Read an SD hashed file completely and check it.
pub fn load(dir: &Path) -> Result<Loaded, LoadError> {
    let p0 = read_sub(dir, "%0")?;
    if p0.len() < HEADER_LEN {
        return Err(LoadError::NotSd);
    }
    let order = match (p0[0], p0[1]) {
        (0x9A, 0x20) => Order::Little,
        (0x20, 0x9A) => Order::Big,
        (0x9D, 0x20) | (0x20, 0x9D) => return Err(LoadError::HalfConverted),
        _ => return Err(LoadError::NotSd),
    };
    let Some(header) = Header::parse(&p0, order) else { return Err(LoadError::NotSd) };
    if header.version > 2 {
        return Err(LoadError::Version(header.version));
    }
    if header.hash_type != 0 {
        return Err(LoadError::HashType(header.hash_type));
    }
    let g = i64::from(header.group_size);
    if !(1024..=8192).contains(&g) || g % 1024 != 0 {
        return damaged(format!("the group size {} is not 1024 times 1 to 8", g));
    }
    let g = g as usize;
    if header.modulus < 1 {
        return damaged("the modulus is below 1");
    }
    if header.min_modulus < 1 {
        return damaged("the minimum modulus is below 1");
    }
    let modulus = header.modulus as usize;
    if i64::from(header.mod_value) != i64::from(hash::mod_value_for(modulus as u32)) {
        return damaged("the mod value is not the smallest power of two that holds the modulus");
    }
    let h = if header.version == 0 { 1024 } else { g };
    if p0.len() < h + modulus * g {
        return damaged(format!("the primary subfile is too short for {} groups", modulus));
    }
    let p1 = read_sub(dir, "%1")?;
    if p1.len() < h || (p1.len() - h) % g != 0 {
        return damaged("the overflow subfile does not hold a whole number of blocks");
    }
    if order.u16(&p1, 0) != SD_OVERFLOW || i64::from(order.i32(&p1, 2)) != g as i64 {
        return damaged("the overflow subfile's magic number or group size is wrong");
    }
    let nblocks = (p1.len() - h) / g;
    let mut w = Walker { p0: &p0, p1: &p1, o: order, g, h, version: header.version, seen: vec![false; nblocks + 1] };
    let fold = header.fold_ids();
    let mut entries = Vec::new();
    let mut ids: HashSet<Vec<u8>> = HashSet::new();
    for group in 1..=modulus {
        let at = h + (group - 1) * g;
        let mut blk: &[u8] = &w.p0[at..at + g];
        loop {
            let used = i64::from(order.i16(blk, 4));
            if used < 8 || used > g as i64 {
                return damaged(format!("group {} has a block with used bytes {}", group, used));
            }
            if blk[6] != 0 {
                return damaged(format!("group {} has a block that is not a data block", group));
            }
            let used = used as usize;
            let mut off = 8;
            while off < used {
                if off + 8 > used {
                    return damaged(format!("group {} has an entry cut short", group));
                }
                let size = i64::from(order.i16(blk, off));
                if size < 8 || size % 4 != 0 || off as i64 + size > used as i64 {
                    return damaged(format!("group {} has an entry of size {}", group, size));
                }
                let size = size as usize;
                let flags = blk[off + 2];
                let idlen = blk[off + 3] as usize;
                let dlen = order.i32(blk, off + 4);
                if idlen == 0 || 8 + idlen > size {
                    return damaged(format!("group {} has an entry with a bad id length", group));
                }
                if flags > 1 {
                    return damaged(format!("group {} has an entry with flags {}", group, flags));
                }
                let id = blk[off + 8..off + 8 + idlen].to_vec();
                let data = if flags == 1 {
                    w.big_record(dlen, &id)?
                } else {
                    if dlen < 0 || 8 + idlen + dlen as usize > size {
                        return damaged(format!("record {} has a data length beyond its entry", shown(&id)));
                    }
                    blk[off + 8 + idlen..off + 8 + idlen + dlen as usize].to_vec()
                };
                let want = hash::group_of(&id, fold, modulus as u32, header.mod_value as u32) as usize;
                if want != group {
                    return damaged(format!("record {} is in group {} but belongs in group {}", shown(&id), group, want));
                }
                let key = if fold { id.to_ascii_uppercase() } else { id.clone() };
                if !ids.insert(key) {
                    return damaged(format!("record {} appears twice", shown(&id)));
                }
                entries.push(Entry { id, data, entry_size: size as u32 });
                off += size;
            }
            let next = order.i32(blk, 0);
            if next == 0 {
                break;
            }
            let n = w.take(next)?;
            blk = w.block(n);
        }
    }
    Ok(Loaded { header, order, entries })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_ids() {
        assert_eq!(shown(b"a b\\c"), "a b\\\\c");
        assert_eq!(shown(&[b'c', 0xE9, 0x1A]), "c\\xe9\\x1a");
    }
}
