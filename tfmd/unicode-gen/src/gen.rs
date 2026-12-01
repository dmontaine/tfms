// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The six generated table files.  Every table is a sorted static array searched by binary
//! search (ranges, strided ranges and runs keep them small); the lookup code is in the `text`
//! crate.

use crate::ucd::*;
use std::collections::{BTreeMap, HashMap};

fn tup3(a: u32, b: u32, c: u32) -> String {
    format!("(0x{a:x}, 0x{b:x}, {c})")
}

fn range_items(r: &[(u32, u32)]) -> Vec<String> {
    r.iter().map(|&(a, b)| format!("(0x{a:x}, 0x{b:x})")).collect()
}

// ---------------------------------------------------------------------------------------------
// normalization.rs
// ---------------------------------------------------------------------------------------------

pub fn normalization(u: &Ucd, ud: &UnicodeData) -> Result<Out, String> {
    let udl = u.load("UnicodeData.txt")?;
    let dnp = u.load("DerivedNormalizationProps.txt")?;
    let excl = u.load("CompositionExclusions.txt")?;
    let fce_ranges = property_ranges(&dnp, "Full_Composition_Exclusion")?;
    let fce = flags_from(&fce_ranges);
    // every code point of CompositionExclusions.txt must be in the derived property
    for line in excl.text.lines() {
        if let Some(f) = fields(line) {
            let (lo, hi) = cp_range(f[0])?;
            for cp in lo..=hi {
                if !fce[cp as usize] {
                    return Err(format!("CompositionExclusions U+{cp:04X} missing from Full_Composition_Exclusion"));
                }
            }
        }
    }
    let mut o = Out::new(
        "normalization.rs",
        "Normalization data: canonical combining classes, full canonical decompositions, primary composites.",
        &[&udl, &dnp, &excl],
        &u.licence()?,
    );

    // combining classes
    let ccc = runs(&ud.ccc);
    let items: Vec<String> = ccc.iter().map(|&(a, b, c)| tup3(a, b, c as u32)).collect();
    o.array(
        "Canonical combining class ranges (lo, hi, class), class never 0, sorted.",
        "CCC",
        "(u32, u32, u8)",
        12,
        &items,
        4,
    );

    // full canonical decompositions
    fn expand(cp: u32, canon: &BTreeMap<u32, Vec<u32>>, out: &mut Vec<u32>) {
        match canon.get(&cp) {
            Some(d) => {
                for &x in d {
                    expand(x, canon, out);
                }
            }
            None => out.push(cp),
        }
    }
    let mut pool: Vec<u32> = Vec::new();
    let mut index: Vec<String> = Vec::new();
    for &cp in ud.canon.keys() {
        let mut full = Vec::new();
        expand(cp, &ud.canon, &mut full);
        if full.len() > 255 || pool.len() > 65_000 {
            return Err("decomposition pool too large for u16 offsets".into());
        }
        index.push(format!("({}, {}, {})", ch(cp), pool.len(), full.len()));
        pool.extend(full);
    }
    o.array(
        "Full canonical decomposition index (code point, offset into DECOMP_POOL, length), sorted by code\npoint. Hangul syllables are not here: they are decomposed by arithmetic.",
        "DECOMP_INDEX",
        "(char, u16, u8)",
        8,
        &index,
        3,
    );
    let pool_items: Vec<String> = pool.iter().map(|&c| ch(c)).collect();
    o.array("The characters of the full decompositions.", "DECOMP_POOL", "char", 4, &pool_items, 10);

    // primary composites: pairs from the one-step mapping, excluding Full_Composition_Exclusion
    let mut pairs: Vec<(u32, u32, u32)> = Vec::new();
    for (&cp, d) in &ud.canon {
        match d.len() {
            1 => {
                if !fce[cp as usize] {
                    return Err(format!("singleton decomposition U+{cp:04X} not excluded from composition"));
                }
            }
            2 => {
                if !fce[cp as usize] {
                    pairs.push((d[0], d[1], cp));
                }
            }
            n => return Err(format!("U+{cp:04X}: canonical decomposition of {n} characters")),
        }
    }
    pairs.sort();
    for w in pairs.windows(2) {
        if (w[0].0, w[0].1) == (w[1].0, w[1].1) {
            return Err("two composites for one pair".into());
        }
    }
    let items: Vec<String> = pairs.iter().map(|&(a, b, c)| format!("({}, {}, {})", ch(a), ch(b), ch(c))).collect();
    o.array(
        "Primary composites (first, second, composite), sorted by (first, second).",
        "COMPOSE",
        "(char, char, char)",
        12,
        &items,
        3,
    );
    Ok(o)
}

// ---------------------------------------------------------------------------------------------
// casefold.rs
// ---------------------------------------------------------------------------------------------

/// Group sorted (code point, target) simple mappings into strided runs (lo, hi, step, delta).
pub fn fold_runs(simple: &[(u32, u32)]) -> Vec<(u32, u32, u32, i64)> {
    let mut out: Vec<(u32, u32, u32, i64)> = Vec::new();
    for &(cp, to) in simple {
        let delta = to as i64 - cp as i64;
        if let Some(last) = out.last_mut() {
            if last.3 == delta {
                if last.0 == last.1 {
                    // a run of one: this one sets the step
                    let gap = cp - last.1;
                    if gap >= 1 && gap <= 255 {
                        last.1 = cp;
                        last.2 = gap;
                        continue;
                    }
                } else if cp - last.1 == last.2 {
                    last.1 = cp;
                    continue;
                }
            }
        }
        out.push((cp, cp, 1, delta));
    }
    out
}

pub fn casefold(u: &Ucd) -> Result<Out, String> {
    let cf = u.load("CaseFolding.txt")?;
    let mut simple: Vec<(u32, u32)> = Vec::new();
    let mut full: Vec<(u32, Vec<u32>)> = Vec::new();
    for line in cf.text.lines() {
        let Some(f) = fields(line) else { continue };
        if f.len() < 3 {
            return Err(format!("CaseFolding.txt: bad line {line:?}"));
        }
        let cp = hex_cp(f[0])?;
        let targets: Result<Vec<u32>, String> = f[2].split_whitespace().map(hex_cp).collect();
        let targets = targets?;
        match f[1] {
            "C" => {
                if targets.len() != 1 {
                    return Err("status C with several characters".into());
                }
                simple.push((cp, targets[0]));
            }
            "F" => full.push((cp, targets)),
            "S" | "T" => {}
            other => return Err(format!("CaseFolding.txt: unknown status {other:?}")),
        }
    }
    simple.sort();
    full.sort();
    let mut o = Out::new(
        "casefold.rs",
        "Full case folding: statuses C (common) and F (full) of CaseFolding.txt; S and T are not used.",
        &[&cf],
        &u.licence()?,
    );
    let runs = fold_runs(&simple);
    let items: Vec<String> =
        runs.iter().map(|&(lo, hi, step, d)| format!("(0x{lo:x}, 0x{hi:x}, {step}, {d})")).collect();
    o.array(
        "Simple (status C) foldings as strided runs (lo, hi, step, delta): every lo + k*step up to hi\nfolds to itself + delta. Sorted by lo.",
        "FOLD_C",
        "(u32, u32, u32, i32)",
        16,
        &items,
        3,
    );
    let items: Vec<String> = full
        .iter()
        .map(|(cp, t)| {
            let s: String = t.iter().map(|&c| format!("\\u{{{c:x}}}")).collect();
            format!("({}, \"{}\")", ch(*cp), s)
        })
        .collect();
    o.array(
        "Full (status F) foldings: a character that folds to more than one, sorted by code point.",
        "FOLD_F",
        "(char, &str)",
        24 + 3 * 4,
        &items,
        3,
    );
    Ok(o)
}

// ---------------------------------------------------------------------------------------------
// width.rs
// ---------------------------------------------------------------------------------------------

pub fn width(u: &Ucd, ud: &UnicodeData) -> Result<Out, String> {
    let eaw = u.load("EastAsianWidth.txt")?;
    let udl = u.load("UnicodeData.txt")?;
    let dcp = u.load("DerivedCoreProperties.txt")?;
    let emoji = u.load("emoji/emoji-data.txt")?;
    let mut o = Out::new(
        "width.rs",
        "Display width data: East Asian Wide and Fullwidth, zero-width ranges, emoji properties.",
        &[&eaw, &udl, &dcp, &emoji],
        &u.licence()?,
    );
    let mut wide = property_ranges(&eaw, "W")?;
    wide.extend(property_ranges(&eaw, "F")?);
    let wide = merge(wide);
    let dicp = flags_from(&property_ranges(&dcp, "Default_Ignorable_Code_Point")?);
    let mut zero = Vec::new();
    for cp in 0..=MAX_CP {
        let g = &ud.gc[cp as usize];
        let z = matches!(g, b"Mn" | b"Me" | b"Cf" | b"Cc") || dicp[cp as usize];
        if z {
            zero.push((cp, cp));
        }
    }
    let zero = merge(zero);
    o.array(
        "East Asian Wide (W) and Fullwidth (F) ranges: two columns.",
        "WIDE",
        "(u32, u32)",
        8,
        &range_items(&wide),
        5,
    );
    o.array(
        "Zero-width ranges: general category Mn, Me, Cf or Cc, or Default_Ignorable_Code_Point.",
        "ZERO",
        "(u32, u32)",
        8,
        &range_items(&zero),
        5,
    );
    o.array("Emoji property ranges.", "EMOJI", "(u32, u32)", 8, &range_items(&property_ranges(&emoji, "Emoji")?), 5);
    o.array(
        "Emoji_Presentation property ranges.",
        "EMOJI_PRESENTATION",
        "(u32, u32)",
        8,
        &range_items(&property_ranges(&emoji, "Emoji_Presentation")?),
        5,
    );
    Ok(o)
}

// ---------------------------------------------------------------------------------------------
// graphemes.rs
// ---------------------------------------------------------------------------------------------

pub fn graphemes(u: &Ucd) -> Result<Out, String> {
    let gbp = u.load("auxiliary/GraphemeBreakProperty.txt")?;
    let dcp = u.load("DerivedCoreProperties.txt")?;
    let emoji = u.load("emoji/emoji-data.txt")?;
    let mut o = Out::new(
        "graphemes.rs",
        "Extended grapheme cluster data (UAX #29): Grapheme_Cluster_Break, Extended_Pictographic, Indic_Conjunct_Break.\nFlags: bits 0-3 break class (1 CR, 2 LF, 3 Control, 4 Extend, 5 ZWJ, 6 Regional_Indicator, 7 Prepend,\n8 SpacingMark, 9 L, 10 V, 11 T; 12 LV and 13 LVT only inside the Hangul syllable block, which is\nby arithmetic), bit 4 Extended_Pictographic, bits 5-6 InCB (1 Linker, 2 Consonant, 3 Extend).",
        &[&gbp, &dcp, &emoji],
        &u.licence()?,
    );
    let mut flags = vec![0u8; MAX_CP as usize + 1];
    let mut hangul: Vec<(u32, u8)> = Vec::new();
    for line in gbp.text.lines() {
        let Some(f) = fields(line) else { continue };
        let (lo, hi) = cp_range(f[0])?;
        let v: u8 = match f[1] {
            "CR" => 1,
            "LF" => 2,
            "Control" => 3,
            "Extend" => 4,
            "ZWJ" => 5,
            "Regional_Indicator" => 6,
            "Prepend" => 7,
            "SpacingMark" => 8,
            "L" => 9,
            "V" => 10,
            "T" => 11,
            "LV" => 12,
            "LVT" => 13,
            other => return Err(format!("GraphemeBreakProperty.txt: unknown value {other:?}")),
        };
        for cp in lo..=hi {
            if (0xAC00..=0xD7A3).contains(&cp) {
                hangul.push((cp, v));
            } else {
                flags[cp as usize] |= v;
            }
        }
    }
    // the Hangul syllables are LV or LVT by arithmetic: check the file agrees, then leave them out
    hangul.sort();
    if hangul.len() != 0xD7A3 - 0xAC00 + 1 {
        return Err("GraphemeBreakProperty.txt does not list every Hangul syllable".into());
    }
    for (cp, v) in hangul {
        let want = if (cp - 0xAC00) % 28 == 0 { 12 } else { 13 };
        if v != want {
            return Err(format!("Hangul syllable U+{cp:04X} is not {want} by arithmetic"));
        }
    }
    for (lo, hi) in property_ranges(&emoji, "Extended_Pictographic")? {
        for cp in lo..=hi {
            flags[cp as usize] |= 0x10;
        }
    }
    for line in dcp.text.lines() {
        let Some(f) = fields(line) else { continue };
        if f.len() == 3 && f[1] == "InCB" {
            let v: u8 = match f[2] {
                "Linker" => 1,
                "Consonant" => 2,
                "Extend" => 3,
                other => return Err(format!("unknown InCB value {other:?}")),
            };
            let (lo, hi) = cp_range(f[0])?;
            for cp in lo..=hi {
                flags[cp as usize] |= v << 5;
            }
        }
    }
    let items: Vec<String> = runs(&flags).iter().map(|&(a, b, c)| tup3(a, b, c as u32)).collect();
    o.array("Grapheme data ranges (lo, hi, flags), sorted.", "GRAPHEME", "(u32, u32, u8)", 12, &items, 4);
    Ok(o)
}

// ---------------------------------------------------------------------------------------------
// invisible.rs
// ---------------------------------------------------------------------------------------------

/// Id hygiene classes.
pub const CLASS_CONTROL: u8 = 1;
pub const CLASS_BIDI: u8 = 2;
pub const CLASS_INVISIBLE: u8 = 3;
pub const CLASS_VARIATION: u8 = 4;
pub const CLASS_MARK: u8 = 5;

pub fn invisible(u: &Ucd, ud: &UnicodeData) -> Result<Out, String> {
    let udl = u.load("UnicodeData.txt")?;
    let dcp = u.load("DerivedCoreProperties.txt")?;
    let pl = u.load("PropList.txt")?;
    let mut o = Out::new(
        "invisible.rs",
        "Id hygiene classes: 1 control (Cc, Zl, Zp), 2 bidirectional control, 3 invisible (Default_Ignorable_Code_Point\nexcept variation selectors), 4 variation selector, 5 combining mark (Mn, Mc, Me). A code point is in\nthe first class that applies.",
        &[&udl, &dcp, &pl],
        &u.licence()?,
    );
    let dicp = flags_from(&property_ranges(&dcp, "Default_Ignorable_Code_Point")?);
    let bidi = flags_from(&property_ranges(&pl, "Bidi_Control")?);
    let vs = flags_from(&property_ranges(&pl, "Variation_Selector")?);
    let mut cls = vec![0u8; MAX_CP as usize + 1];
    for cp in 0..=MAX_CP {
        let i = cp as usize;
        let g = &ud.gc[i];
        cls[i] = if matches!(g, b"Cc" | b"Zl" | b"Zp") {
            CLASS_CONTROL
        } else if bidi[i] {
            CLASS_BIDI
        } else if vs[i] {
            CLASS_VARIATION
        } else if dicp[i] {
            CLASS_INVISIBLE
        } else if g[0] == b'M' {
            CLASS_MARK
        } else {
            0
        };
    }
    let items: Vec<String> = runs(&cls).iter().map(|&(a, b, c)| tup3(a, b, c as u32)).collect();
    o.array("Id hygiene ranges (lo, hi, class), sorted.", "ID_CLASSES", "(u32, u32, u8)", 12, &items, 4);
    Ok(o)
}

// ---------------------------------------------------------------------------------------------
// assigned.rs
// ---------------------------------------------------------------------------------------------

/// The assigned code points a passphrase may hold: every code point with a general category other than Cn (unassigned, which
/// includes the noncharacters), Co (private use) and Cs (surrogates).
pub fn assigned(u: &Ucd, ud: &UnicodeData) -> Result<Out, String> {
    let udl = u.load("UnicodeData.txt")?;
    let mut o = Out::new(
        "assigned.rs",
        "Assigned code points: every code point whose general category is not Cn (unassigned; the noncharacters are Cn),\nCo (private use) or Cs (surrogate).",
        &[&udl],
        &u.licence()?,
    );
    let mut flags = vec![0u8; MAX_CP as usize + 1];
    for cp in 0..=MAX_CP {
        let g = &ud.gc[cp as usize];
        flags[cp as usize] = if matches!(g, b"Cn" | b"Co" | b"Cs") { 0 } else { 1 };
    }
    let items: Vec<String> = runs(&flags).iter().map(|&(a, b, c)| tup3(a, b, c as u32)).collect();
    o.array("Assigned ranges (lo, hi, 1), sorted.", "ASSIGNED", "(u32, u32, u8)", 12, &items, 4);
    Ok(o)
}

// ---------------------------------------------------------------------------------------------
// collation.rs
// ---------------------------------------------------------------------------------------------

/// One collation element packed in 32 bits: primary 16 | secondary 9 | tertiary 6 | variable 1.
pub fn pack_ce(p: u32, s: u32, t: u32, var: bool) -> Result<u32, String> {
    if p > 0xFFFF || s > 0x1FF || t > 0x3F {
        return Err(format!("weights do not fit: {p:X}.{s:X}.{t:X}"));
    }
    Ok((p << 16) | (s << 7) | (t << 1) | var as u32)
}

fn parse_ces(s: &str) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let Some(end) = rest.find(']') else { return Err(format!("bad element list {s:?}")) };
        let one = &rest[..end];
        if !one.starts_with('[') {
            return Err(format!("bad element {one:?}"));
        }
        let var = match one.as_bytes()[1] {
            b'*' => true,
            b'.' => false,
            _ => return Err(format!("bad element {one:?}")),
        };
        let w: Vec<&str> = one[2..].split('.').collect();
        if w.len() != 3 {
            return Err(format!("element with {} weights: {one:?}", w.len()));
        }
        let h = |x: &str| u32::from_str_radix(x, 16).map_err(|_| format!("bad weight {x:?}"));
        out.push(pack_ce(h(w[0])?, h(w[1])?, h(w[2])?, var)?);
        rest = rest[end + 1..].trim_start();
    }
    if out.is_empty() {
        return Err(format!("no elements in {s:?}"));
    }
    Ok(out)
}

pub fn collation(u: &Ucd, ud: &UnicodeData) -> Result<Out, String> {
    let ak = u.load("allkeys.txt")?;
    let pl = u.load("PropList.txt")?;
    let blocks = u.load("Blocks.txt")?;
    let udl = u.load("UnicodeData.txt")?;
    let mut o = Out::new(
        "collation.rs",
        "The Default Unicode Collation Element Table (DUCET, allkeys.txt) and the implicit-weight data.\nCollation element: bits 31-16 primary, 15-7 secondary, 6-1 tertiary, bit 0 variable.",
        &[&ak, &pl, &blocks, &udl],
        &u.licence()?,
    );
    let mut entries: BTreeMap<Vec<u32>, Vec<u32>> = BTreeMap::new();
    let mut implicit: Vec<(u32, u32, u32)> = Vec::new();
    let mut version = String::new();
    for line in ak.text.lines() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(v) = line.strip_prefix("@version") {
            version = v.trim().to_string();
            continue;
        }
        if let Some(rest) = line.strip_prefix("@implicitweights") {
            let body = rest.split('#').next().unwrap_or("");
            let (r, a) = body.split_once(';').ok_or("bad @implicitweights line")?;
            let (lo, hi) = cp_range(r.trim())?;
            implicit.push((lo, hi, hex_cp(a)?));
            continue;
        }
        if line.starts_with('@') {
            return Err(format!("allkeys.txt: unknown directive {line:?}"));
        }
        let body = line.split('#').next().unwrap_or("");
        let (k, v) = body.split_once(';').ok_or_else(|| format!("allkeys.txt: bad line {line:?}"))?;
        let key: Result<Vec<u32>, String> = k.split_whitespace().map(hex_cp).collect();
        let key = key?;
        let ces = parse_ces(v)?;
        if entries.insert(key, ces).is_some() {
            return Err(format!("allkeys.txt: duplicate key in {line:?}"));
        }
    }
    if version != UNICODE_VERSION {
        return Err(format!("allkeys.txt is version {version:?}, not {UNICODE_VERSION}"));
    }
    if entries.keys().any(|k| k.is_empty() || k.len() > 3) {
        return Err("allkeys.txt: a key longer than three code points".into());
    }

    let mut pool: Vec<u32> = Vec::new();
    let mut seen: HashMap<Vec<u32>, usize> = HashMap::new();
    let mut intern = |ces: &Vec<u32>| -> Result<u32, String> {
        let start = match seen.get(ces) {
            Some(&s) => s,
            None => {
                let s = pool.len();
                pool.extend_from_slice(ces);
                seen.insert(ces.clone(), s);
                s
            }
        };
        if start >= (1 << 24) || ces.len() > 255 {
            return Err("collation element pool too large".into());
        }
        Ok(((start as u32) << 8) | ces.len() as u32)
    };

    // singles that can be reached after NFD (a code point with a canonical decomposition cannot)
    let mut singles: Vec<(u32, Vec<u32>)> = Vec::new();
    let mut contractions: Vec<(Vec<u32>, Vec<u32>)> = Vec::new();
    let mut dropped = 0usize;
    for (k, v) in &entries {
        if k.len() == 1 {
            if ud.canon.contains_key(&k[0]) {
                dropped += 1;
            } else {
                singles.push((k[0], v.clone()));
            }
        } else {
            contractions.push((k.clone(), v.clone()));
        }
    }

    // runs of consecutive code points with consecutive primaries and equal other weights
    let same_but_primary = |a: u32, b: u32| (a & 0xFFFF) == (b & 0xFFFF) && (b >> 16) == (a >> 16) + 1;
    let mut run_items: Vec<String> = Vec::new();
    let mut single_items: Vec<String> = Vec::new();
    let mut i = 0;
    while i < singles.len() {
        let mut j = i;
        if singles[i].1.len() == 1 {
            while j + 1 < singles.len()
                && singles[j + 1].1.len() == 1
                && singles[j + 1].0 == singles[j].0 + 1
                && same_but_primary(singles[j].1[0], singles[j + 1].1[0])
            {
                j += 1;
            }
        }
        if j - i >= 2 {
            run_items.push(format!("(0x{:x}, 0x{:x}, 0x{:08x})", singles[i].0, singles[j].0, singles[i].1[0]));
            i = j + 1;
        } else {
            let packed = intern(&singles[i].1)?;
            single_items.push(format!("(0x{:x}, 0x{:x})", singles[i].0, packed));
            i += 1;
        }
    }
    let mut contr_items = Vec::new();
    for (k, v) in &contractions {
        let packed = intern(v)?;
        contr_items.push(format!(
            "(0x{:x}, 0x{:x}, 0x{:x}, 0x{:x})",
            k[0],
            k[1],
            k.get(2).copied().unwrap_or(0),
            packed
        ));
    }
    o.constant(
        "Single-code-point entries dropped because the code point has a canonical decomposition (never looked up after NFD).",
        "DROPPED_DECOMPOSABLE",
        "usize",
        &dropped.to_string(),
    );
    let pool_items: Vec<String> = pool.iter().map(|c| format!("0x{c:08x}")).collect();
    o.array("Pool of collation elements, shared by every entry.", "CE_POOL", "u32", 4, &pool_items, 8);
    o.array(
        "Runs of consecutive code points, each with one element whose primary rises by one per code point\n(lo, hi, first element).",
        "CE_RUNS",
        "(u32, u32, u32)",
        12,
        &run_items,
        3,
    );
    o.array(
        "Single code points (code point, pool offset << 8 | element count), sorted by code point.",
        "CE_SINGLE",
        "(u32, u32)",
        8,
        &single_items,
        5,
    );
    o.array(
        "Contractions of two or three code points (first, second, third or 0, pool offset << 8 | count),\nsorted by the three code points.",
        "CE_CONTRACTIONS",
        "(u32, u32, u32, u32)",
        16,
        &contr_items,
        3,
    );

    // implicit weights
    let mut base: BTreeMap<u32, u32> = BTreeMap::new();
    for &(lo, _, a) in &implicit {
        let e = base.entry(a).or_insert(lo);
        if lo < *e {
            *e = lo;
        }
    }
    implicit.sort();
    let items: Vec<String> =
        implicit.iter().map(|&(lo, hi, a)| format!("(0x{lo:x}, 0x{hi:x}, 0x{a:x}, 0x{:x})", base[&a])).collect();
    o.array(
        "@implicitweights ranges (lo, hi, first primary, offset): primary a, then (cp - offset) | 0x8000.",
        "IMPLICIT_RANGES",
        "(u32, u32, u32, u32)",
        16,
        &items,
        2,
    );
    let uni = property_ranges(&pl, "Unified_Ideograph")?;
    o.array(
        "Unified_Ideograph ranges (implicit weights: FB40 in the two core blocks, FB80 elsewhere).",
        "UNIFIED_IDEOGRAPH",
        "(u32, u32)",
        8,
        &range_items(&uni),
        5,
    );
    let mut core = Vec::new();
    for line in blocks.text.lines() {
        if let Some(f) = fields(line) {
            if f.len() == 2 && (f[1] == "CJK Unified Ideographs" || f[1] == "CJK Compatibility Ideographs") {
                core.push(cp_range(f[0])?);
            }
        }
    }
    if core.len() != 2 {
        return Err("Blocks.txt: CJK Unified Ideographs / CJK Compatibility Ideographs not found".into());
    }
    o.array(
        "The blocks whose Unified_Ideograph code points take the core primary base FB40.",
        "CORE_HAN_BLOCKS",
        "(u32, u32)",
        8,
        &range_items(&core),
        2,
    );
    Ok(o)
}
