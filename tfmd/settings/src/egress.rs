// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The check of the AI helper's egress base (`ai_egress_base`): a plain-http address on THIS machine,
//! with no path, such as `http://127.0.0.1:8180`.  The data goes to it unencrypted, so it must never
//! leave the machine.  The one rule, kept here so that the registry and the helper cannot differ.

use std::net::IpAddr;

const MSG: &str = "the egress base is a plain http address on this machine with no path, such as http://127.0.0.1:8180";

/// Ok when `s` is such an address.
pub fn check(s: &str) -> Result<(), String> {
    let s = s.trim();
    let Some(rest) = s.strip_prefix("http://") else { return Err(MSG.into()) };
    if rest.is_empty() || s.len() > 300 || s.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '?' | '#' | '@' | '\\')) {
        return Err(MSG.into());
    }
    // no path: nothing after the host and port, bar one trailing slash
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains('/') {
        return Err(MSG.into());
    }
    let (host, port) = if let Some(inner) = rest.strip_prefix('[') {
        let end = inner.find(']').ok_or_else(|| MSG.to_string())?;
        let after = &inner[end + 1..];
        let port = match after.strip_prefix(':') {
            Some(p) => Some(p),
            None if after.is_empty() => None,
            None => return Err(MSG.into()),
        };
        (inner[..end].to_string(), port)
    } else {
        match rest.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (rest.to_string(), None),
        }
    };
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_')) {
        return Err(MSG.into());
    }
    if let Some(p) = port {
        p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| MSG.to_string())?;
    }
    let host = host.to_ascii_lowercase();
    let machine = host == "localhost" || host.ends_with(".localhost") || host.parse::<IpAddr>().is_ok_and(|a| a.is_loopback());
    if machine {
        Ok(())
    } else {
        Err(MSG.into())
    }
}
