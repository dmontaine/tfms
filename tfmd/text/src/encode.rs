// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Web helpers (design section 7): base64 (RFC 4648), URL percent-encoding (RFC 3986) and HTML
//! escaping.  Decoders are strict and report errors; nothing is silently repaired.

use crate::error::{Error, Result};

const STD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URLSAFE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn b64_encode(data: &[u8], alpha: &[u8; 64], pad: bool) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(alpha[(n >> 18) as usize & 63] as char);
        out.push(alpha[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(alpha[(n >> 6) as usize & 63] as char);
        } else if pad {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(alpha[n as usize & 63] as char);
        } else if pad {
            out.push('=');
        }
    }
    out
}

fn b64_decode(s: &str, alpha: &[u8; 64], pad: bool) -> Result<Vec<u8>> {
    let bad = |m: &str| Err(Error::Encoding(format!("base64: {m}")));
    let mut rev = [255u8; 256];
    for (i, &c) in alpha.iter().enumerate() {
        rev[c as usize] = i as u8;
    }
    let b = s.as_bytes();
    let mut body = b;
    let mut pads = 0;
    while body.last() == Some(&b'=') {
        body = &body[..body.len() - 1];
        pads += 1;
    }
    if pad {
        if b.len() % 4 != 0 || pads > 2 {
            return bad("length or padding is wrong");
        }
    } else if pads > 0 {
        return bad("padding not allowed");
    }
    if body.len() % 4 == 1 {
        return bad("length is impossible");
    }
    let mut out = Vec::with_capacity(body.len() / 4 * 3 + 2);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for &c in body {
        let v = rev[c as usize];
        if v == 255 {
            return bad("character outside the alphabet");
        }
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    if acc != 0 {
        return bad("non-zero trailing bits");
    }
    if pad && pads != (4 - body.len() % 4) % 4 {
        return bad("padding does not match the length");
    }
    Ok(out)
}

/// Standard base64 with padding.
pub fn base64_encode(data: &[u8]) -> String {
    b64_encode(data, STD, true)
}
/// Strict decoder for [`base64_encode`]'s output.
pub fn base64_decode(s: &str) -> Result<Vec<u8>> {
    b64_decode(s, STD, true)
}
/// URL-safe base64 without padding.
pub fn base64url_encode(data: &[u8]) -> String {
    b64_encode(data, URLSAFE, false)
}
pub fn base64url_decode(s: &str) -> Result<Vec<u8>> {
    b64_decode(s, URLSAFE, false)
}

/// Percent-encode every byte except the unreserved set `A-Z a-z 0-9 - . _ ~`.
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Decode `%XX` sequences; a bad sequence or a result that is not UTF-8 is an error.  A plus
/// sign is a plus sign (this is the component form, not the form-encoded one).
pub fn url_decode(s: &str) -> Result<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
            let Some(v) = h.and_then(|h| u8::from_str_radix(h, 16).ok()) else {
                return Err(Error::Encoding(format!("url: bad percent sequence at byte {i}")));
            };
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|e| Error::InvalidUtf8 { offset: e.utf8_error().valid_up_to() })
}

/// Escape `& < > " '` for HTML text and attribute values.
pub fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Undo [`html_escape`] and read numeric references (`&#65;`, `&#x41;`).  An unknown entity is
/// left as written.
pub fn html_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        let tail = &rest[p..];
        let Some(semi) = tail.find(';').filter(|&k| k <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let ent = &tail[1..semi];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix('#')
                .and_then(|n| match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok(),
                    None => n.parse::<u32>().ok(),
                })
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}
