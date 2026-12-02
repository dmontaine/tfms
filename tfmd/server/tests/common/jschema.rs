// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A small JSON Schema checker (the draft 2020-12 subset the MCP schema uses: `$ref` to a local
//! `$defs` entry, `type`, `properties`, `required`, `additionalProperties`, `items`, `enum`,
//! `const`, `allOf`, `anyOf`, `minimum`, `maximum`, `maxItems`), and the loader of the vendored
//! MCP 2026-07-28 schema, which refuses a file whose sha256 differs from the pinned one.
#![allow(dead_code)]

use std::sync::OnceLock;
use text::json::{self, Json};

/// Where the pinned schema lives (read only) and the digest it must have.
// Relative to this crate (tfmd/server; the folder keeps its working name), so the project can move (it moved to ~/TFMDProject/tfmd on 23 Nov 2026).
pub const SCHEMA_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../thirdparty/mcp/schema.json");
pub const SCHEMA_SHA256: &str = "907dcebce6aaeb16c21421ffef8c207093d88b9442fee340658a99cacb06b551";

/// SHA-256 (FIPS 180-4), for checking the vendored file.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
        0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
        0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    h.iter().map(|x| format!("{:08x}", x)).collect()
}

static SCHEMA: OnceLock<Json> = OnceLock::new();

/// The vendored MCP schema, after its digest was checked. Panics (the test refuses to run) when
/// the file is missing or is not the pinned one.
pub fn mcp_schema() -> &'static Json {
    SCHEMA.get_or_init(|| {
        let bytes = std::fs::read(SCHEMA_PATH).unwrap_or_else(|e| panic!("the vendored MCP schema {} cannot be read: {}", SCHEMA_PATH, e));
        let got = sha256_hex(&bytes);
        assert_eq!(got, SCHEMA_SHA256, "the vendored MCP schema is not the pinned file: refusing to test against it");
        json::parse(std::str::from_utf8(&bytes).expect("UTF-8")).expect("the schema is JSON")
    })
}

fn member<'a>(j: &'a Json, k: &str) -> Option<&'a Json> {
    match j {
        Json::Obj(v) => v.iter().find(|(n, _)| n == k).map(|(_, x)| x),
        _ => None,
    }
}

fn type_ok(t: &str, v: &Json) -> bool {
    match (t, v) {
        ("object", Json::Obj(_)) | ("array", Json::Arr(_)) | ("string", Json::Str(_)) | ("boolean", Json::Bool(_)) | ("null", Json::Null) => true,
        ("number", Json::Num(_)) => true,
        ("integer", Json::Num(n)) => n.parse::<i64>().is_ok() || n.parse::<f64>().is_ok_and(|f| f.fract() == 0.0),
        _ => false,
    }
}

fn check(root: &Json, schema: &Json, v: &Json, at: &str) -> Result<(), String> {
    // `true` and `{}` accept anything; `false` accepts nothing.
    match schema {
        Json::Bool(true) => return Ok(()),
        Json::Bool(false) => return Err(format!("{}: nothing is allowed here", at)),
        Json::Obj(_) => {}
        _ => return Err(format!("{}: the schema is not an object", at)),
    }
    if let Some(Json::Str(r)) = member(schema, "$ref") {
        let name = r.strip_prefix("#/$defs/").ok_or_else(|| format!("{}: unsupported $ref {}", at, r))?;
        let target = member(member(root, "$defs").ok_or("no $defs")?, name).ok_or_else(|| format!("{}: unknown definition {}", at, name))?;
        check(root, target, v, at).map_err(|e| format!("{} (via {})", e, name))?;
    }
    if let Some(t) = member(schema, "type") {
        let names: Vec<&str> = match t {
            Json::Str(s) => vec![s.as_str()],
            Json::Arr(a) => a.iter().filter_map(|x| if let Json::Str(s) = x { Some(s.as_str()) } else { None }).collect(),
            _ => vec![],
        };
        if !names.iter().any(|n| type_ok(n, v)) {
            return Err(format!("{}: expected {:?}, got {}", at, names, v.to_text().chars().take(80).collect::<String>()));
        }
    }
    if let Some(c) = member(schema, "const") {
        if c != v {
            return Err(format!("{}: expected the constant {}, got {}", at, c.to_text(), v.to_text().chars().take(80).collect::<String>()));
        }
    }
    if let Some(Json::Arr(e)) = member(schema, "enum") {
        if !e.contains(v) {
            return Err(format!("{}: {} is not one of {}", at, v.to_text(), Json::Arr(e.clone()).to_text()));
        }
    }
    if let (Json::Num(n), Some(Json::Num(lo))) = (v, member(schema, "minimum")) {
        if n.parse::<f64>().unwrap_or(0.0) < lo.parse::<f64>().unwrap_or(0.0) {
            return Err(format!("{}: {} is below {}", at, n, lo));
        }
    }
    if let (Json::Num(n), Some(Json::Num(hi))) = (v, member(schema, "maximum")) {
        if n.parse::<f64>().unwrap_or(0.0) > hi.parse::<f64>().unwrap_or(0.0) {
            return Err(format!("{}: {} is above {}", at, n, hi));
        }
    }
    if let Some(Json::Arr(all)) = member(schema, "allOf") {
        for s in all {
            check(root, s, v, at)?;
        }
    }
    if let Some(Json::Arr(any)) = member(schema, "anyOf") {
        let mut errs = Vec::new();
        for s in any {
            match check(root, s, v, at) {
                Ok(()) => {
                    errs.clear();
                    break;
                }
                Err(e) => errs.push(e),
            }
        }
        if !errs.is_empty() {
            return Err(format!("{}: matches none of the alternatives ({})", at, errs.join(" | ")));
        }
    }
    if let Json::Obj(members) = v {
        if let Some(Json::Arr(req)) = member(schema, "required") {
            for r in req {
                if let Json::Str(name) = r {
                    if !members.iter().any(|(k, _)| k == name) {
                        return Err(format!("{}: the member {} is required", at, name));
                    }
                }
            }
        }
        let props = member(schema, "properties");
        for (k, x) in members {
            match props.and_then(|p| member(p, k)) {
                Some(ps) => check(root, ps, x, &format!("{}.{}", at, k))?,
                None => match member(schema, "additionalProperties") {
                    Some(ap) => check(root, ap, x, &format!("{}.{}", at, k))?,
                    None => {}
                },
            }
        }
    }
    if let Json::Arr(items) = v {
        if let Some(Json::Num(m)) = member(schema, "maxItems") {
            if items.len() as u64 > m.parse::<u64>().unwrap_or(u64::MAX) {
                return Err(format!("{}: more than {} items", at, m));
            }
        }
        if let Some(is) = member(schema, "items") {
            for (i, x) in items.iter().enumerate() {
                check(root, is, x, &format!("{}[{}]", at, i))?;
            }
        }
    }
    Ok(())
}

/// Checks `instance` against the definition `def` of the vendored MCP schema.
pub fn validate_mcp(def: &str, instance: &Json) -> Result<(), String> {
    let root = mcp_schema();
    let target = member(member(root, "$defs").unwrap(), def).unwrap_or_else(|| panic!("the schema has no definition {}", def));
    check(root, target, instance, def)
}

/// As `validate_mcp`, but panics with the problem and the message.
pub fn assert_mcp(def: &str, instance: &Json) {
    if let Err(e) = validate_mcp(def, instance) {
        panic!("not a valid {}: {}\n{}", def, e, instance.to_text());
    }
}

/// Checks `instance` against a schema given as text (a tool's input schema) with no `$ref`s.
pub fn validate_local(schema: &Json, instance: &Json) -> Result<(), String> {
    check(schema, schema, instance, "$")
}
