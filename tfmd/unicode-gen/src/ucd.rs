// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Reading the Unicode Character Database files, and the shared table-writing helpers.

use crate::sha256::sha256_hex;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

pub const MAX_CP: u32 = 0x10FFFF;
pub const UNICODE_VERSION: &str = "17.0.0";

/// A source file that was read: its name relative to the data directory, its text and SHA-256.
pub struct Loaded {
    pub rel: String,
    pub text: String,
    pub sha: String,
}

/// The data directory (by default the pinned copy under `thirdparty/unicode/ucd-17.0.0`) with a
/// cache of what was read.
pub struct Ucd {
    dir: PathBuf,
    licence: PathBuf,
    label: String,
    cache: RefCell<BTreeMap<String, Rc<Loaded>>>,
}

/// The licence file's name inside the pinned data directory: a byte-identical copy of the
/// `unicode-data` package's `/usr/share/doc/unicode-data/copyright`.
pub const PINNED_LICENCE: &str = "debian-copyright";

/// What a generated header prints after the licence's SHA-256 (never an absolute path, so the
/// generated files do not depend on where the repository sits).
pub const LICENCE_LABEL: &str = "debian-copyright (the unicode-data package's /usr/share/doc/unicode-data/copyright)";

impl Ucd {
    /// The data in `dir`; the licence is `dir/debian-copyright`, labelled `LICENCE_LABEL`.
    pub fn new(dir: impl Into<PathBuf>) -> Ucd {
        let dir: PathBuf = dir.into();
        let licence = dir.join(PINNED_LICENCE);
        Ucd { dir, licence, label: LICENCE_LABEL.to_string(), cache: RefCell::new(BTreeMap::new()) }
    }

    /// As `new`, with a licence file elsewhere; its label is its path.
    pub fn with_licence(dir: impl Into<PathBuf>, licence: impl Into<PathBuf>) -> Ucd {
        let licence: PathBuf = licence.into();
        let label = licence.display().to_string();
        Ucd { dir: dir.into(), licence, label, cache: RefCell::new(BTreeMap::new()) }
    }

    /// The licence file, exactly as it is (its `rel` is the fixed label).
    pub fn licence(&self) -> Result<Rc<Loaded>, String> {
        let key = format!("\0licence {}", self.licence.display());
        if let Some(l) = self.cache.borrow().get(&key) {
            return Ok(l.clone());
        }
        let bytes = std::fs::read(&self.licence).map_err(|e| format!("cannot read the licence {}: {e}", self.licence.display()))?;
        let sha = sha256_hex(&bytes);
        let text = String::from_utf8(bytes).map_err(|e| format!("{} is not UTF-8: {e}", self.licence.display()))?;
        let l = Rc::new(Loaded { rel: self.label.clone(), text, sha });
        self.cache.borrow_mut().insert(key, l.clone());
        Ok(l)
    }

    pub fn load(&self, rel: &str) -> Result<Rc<Loaded>, String> {
        if let Some(l) = self.cache.borrow().get(rel) {
            return Ok(l.clone());
        }
        let path = self.dir.join(rel);
        let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let sha = sha256_hex(&bytes);
        let text = String::from_utf8(bytes).map_err(|e| format!("{} is not UTF-8: {e}", path.display()))?;
        let l = Rc::new(Loaded { rel: rel.to_string(), text, sha });
        self.cache.borrow_mut().insert(rel.to_string(), l.clone());
        Ok(l)
    }
}

/// The fields of a data line (comment removed, split at `;`, trimmed); None for a blank line.
pub fn fields(line: &str) -> Option<Vec<&str>> {
    let body = line.split('#').next().unwrap_or("");
    if body.trim().is_empty() {
        return None;
    }
    Some(body.split(';').map(|f| f.trim()).collect())
}

/// `XXXX` or `XXXX..YYYY`.
pub fn cp_range(s: &str) -> Result<(u32, u32), String> {
    let bad = || format!("bad code point range {s:?}");
    let (a, b) = match s.split_once("..") {
        Some((a, b)) => (a, b),
        None => (s, s),
    };
    let lo = u32::from_str_radix(a.trim(), 16).map_err(|_| bad())?;
    let hi = u32::from_str_radix(b.trim(), 16).map_err(|_| bad())?;
    if lo > hi || hi > MAX_CP {
        return Err(bad());
    }
    Ok((lo, hi))
}

pub fn hex_cp(s: &str) -> Result<u32, String> {
    u32::from_str_radix(s.trim(), 16).map_err(|_| format!("bad code point {s:?}"))
}

/// All the ranges of a file whose line is `range ; Property [; ...]` with the given property
/// name in field 1.
pub fn property_ranges(l: &Loaded, property: &str) -> Result<Vec<(u32, u32)>, String> {
    let mut out = Vec::new();
    for line in l.text.lines() {
        if let Some(f) = fields(line) {
            if f.len() >= 2 && f[1] == property {
                out.push(cp_range(f[0])?);
            }
        }
    }
    Ok(merge(out))
}

/// Sort ranges and join the ones that touch or overlap.
pub fn merge(mut v: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    v.sort();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (lo, hi) in v {
        match out.last_mut() {
            Some(last) if lo <= last.1.saturating_add(1) => {
                if hi > last.1 {
                    last.1 = hi;
                }
            }
            _ => out.push((lo, hi)),
        }
    }
    out
}

/// A per-code-point flag array from ranges.
pub fn flags_from(ranges: &[(u32, u32)]) -> Vec<bool> {
    let mut v = vec![false; MAX_CP as usize + 1];
    for &(lo, hi) in ranges {
        for cp in lo..=hi {
            v[cp as usize] = true;
        }
    }
    v
}

/// Run-length encode a per-code-point value array (0 = no entry) into (lo, hi, value).
pub fn runs(values: &[u8]) -> Vec<(u32, u32, u8)> {
    let mut out: Vec<(u32, u32, u8)> = Vec::new();
    for (cp, &v) in values.iter().enumerate() {
        if v == 0 {
            continue;
        }
        let cp = cp as u32;
        match out.last_mut() {
            Some(last) if last.2 == v && last.1 + 1 == cp => last.1 = cp,
            _ => out.push((cp, cp, v)),
        }
    }
    out
}

/// The parsed parts of `UnicodeData.txt` the generator uses.
pub struct UnicodeData {
    /// General category, two letters, per code point (`Cn` where unassigned).
    pub gc: Vec<[u8; 2]>,
    pub ccc: Vec<u8>,
    /// One-step canonical decomposition mappings (no compatibility mappings).
    pub canon: BTreeMap<u32, Vec<u32>>,
}

pub fn parse_unicode_data(l: &Loaded) -> Result<UnicodeData, String> {
    let mut gc = vec![*b"Cn"; MAX_CP as usize + 1];
    let mut ccc = vec![0u8; MAX_CP as usize + 1];
    let mut canon = BTreeMap::new();
    let mut first: Option<u32> = None;
    for line in l.text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split(';').collect();
        if f.len() < 6 {
            return Err(format!("UnicodeData.txt: short line {line:?}"));
        }
        let cp = hex_cp(f[0])?;
        let cat = f[2].as_bytes();
        if cat.len() != 2 {
            return Err(format!("UnicodeData.txt: bad category in {line:?}"));
        }
        let cat = [cat[0], cat[1]];
        let class: u8 = f[3].parse().map_err(|_| format!("UnicodeData.txt: bad class in {line:?}"))?;
        if f[1].ends_with(", First>") {
            first = Some(cp);
            continue;
        }
        let lo = if f[1].ends_with(", Last>") { first.take().ok_or("Last without First")? } else { cp };
        for c in lo..=cp {
            gc[c as usize] = cat;
            ccc[c as usize] = class;
        }
        let d = f[5].trim();
        if !d.is_empty() && !d.starts_with('<') {
            let mut v = Vec::new();
            for p in d.split_whitespace() {
                v.push(hex_cp(p)?);
            }
            canon.insert(cp, v);
        }
    }
    Ok(UnicodeData { gc, ccc, canon })
}

// ---------------------------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------------------------

/// Marks the start of the licence text in a generated file's header; the text is the exact
/// content of the distribution's licence file, every line behind `// ` (a blank line is `//`).
pub const LICENCE_BEGIN: &str = "// ---- Licence text of the Unicode data (exact copy of the file named above) begins ----";
/// Marks the end of the licence text.
pub const LICENCE_END: &str = "// ---- Licence text ends ----";

/// One generated file.
pub struct Out {
    pub name: String,
    head: String,
    text: String,
    /// (table name, entries, approximate bytes in the built binary)
    pub sizes: Vec<(String, usize, usize)>,
}

impl Out {
    pub fn new(name: &str, what: &str, sources: &[&Loaded], licence: &Rc<Loaded>) -> Out {
        let mut t = String::new();
        t.push_str("// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.\n");
        t.push_str("// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.\n");
        t.push_str("// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.\n");
        t.push_str("//\n");
        t.push_str(&format!("// GENERATED by unicode-gen from Unicode {UNICODE_VERSION}. DO NOT EDIT: re-run the generator.\n"));
        for l in what.lines() {
            t.push_str(&format!("// {l}\n"));
        }
        t.push_str("// Sources (SHA-256):\n");
        for s in sources {
            t.push_str(&format!("//   {}  {}\n", s.sha, s.rel));
        }
        t.push_str("//\n");
        t.push_str("// The tables are derived from the Unicode data files and have been MODIFIED (reformatted and\n");
        t.push_str("// reduced into Rust source by unicode-gen).  They are covered by the licence of the\n");
        t.push_str("// distribution's unicode-data package, reproduced exactly below.\n");
        t.push_str(&format!("// Licence source (SHA-256):\n//   {}  {}\n", licence.sha, licence.rel));
        t.push_str(LICENCE_BEGIN);
        t.push('\n');
        for line in licence.text.lines() {
            if line.is_empty() {
                t.push_str("//\n");
            } else {
                t.push_str("// ");
                t.push_str(line);
                t.push('\n');
            }
        }
        t.push_str(LICENCE_END);
        t.push('\n');
        Out { name: name.to_string(), head: t, text: String::new(), sizes: Vec::new() }
    }

    /// The finished file: header, the size summary, then the tables.
    pub fn render(&self) -> String {
        let mut t = self.head.clone();
        let total: usize = self.sizes.iter().map(|s| s.2).sum();
        t.push_str(&format!("// Tables in this file (entries, approximate bytes in the built binary; total {total}):\n"));
        for (n, e, b) in &self.sizes {
            t.push_str(&format!("//   {n}: {e} entries, {b} bytes\n"));
        }
        t.push('\n');
        t.push_str(&self.text);
        t
    }

    /// `pub static NAME: [TY; N] = [ ... ];` with `per_line` items per line.
    pub fn array(&mut self, doc: &str, name: &str, ty: &str, elem_bytes: usize, items: &[String], per_line: usize) {
        for l in doc.lines() {
            self.text.push_str("/// ");
            self.text.push_str(l);
            self.text.push('\n');
        }
        self.text.push_str(&format!("pub static {name}: [{ty}; {}] = [\n", items.len()));
        for chunk in items.chunks(per_line) {
            self.text.push_str("    ");
            self.text.push_str(&chunk.join(", "));
            self.text.push_str(",\n");
        }
        self.text.push_str("];\n\n");
        self.sizes.push((name.to_string(), items.len(), items.len() * elem_bytes));
    }

    pub fn constant(&mut self, doc: &str, name: &str, ty: &str, value: &str) {
        self.text.push_str(&format!("/// {doc}\npub const {name}: {ty} = {value};\n\n"));
    }
}

pub fn ch(cp: u32) -> String {
    format!("'\\u{{{cp:x}}}'")
}
