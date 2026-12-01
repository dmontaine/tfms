// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The ONE id rule (storage step, item 13): a record id has 1 to 4096 bytes, no control character or invisible mark
//! (`text::idcheck`), and no leading or trailing space.  Every path that writes an id (a BASIC `WRITE`, the API, the
//! command line, an import, `rename-id`) asks this function, and `db check-ids` reports with it, so a breach is the same
//! breach everywhere.  The NFC form is not a breach: an id is written in NFC (`text::normalize::nfc`), and an old
//! stored id that is not NFC is reported by `check-ids` beside the rule.

/// The longest id, in bytes.
pub const MAX_ID_BYTES: usize = limits::RECORD_ID_BYTES;

/// Why `id` may not be a record id; Ok when it may.
pub fn check(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("a record id is not empty".to_string());
    }
    if id.len() > MAX_ID_BYTES {
        return Err(format!("a record id has at most {} bytes", MAX_ID_BYTES));
    }
    if let Err(e) = text::idcheck::check_id_hygiene(id) {
        return Err(e.to_string());
    }
    if id.chars().next().is_some_and(char::is_whitespace) {
        return Err("a record id does not start with a space".to_string());
    }
    if id.chars().next_back().is_some_and(char::is_whitespace) {
        return Err("a record id does not end with a space".to_string());
    }
    Ok(())
}

/// As `check`, for the bytes of an id: bytes that are not UTF-8 are a breach too.
pub fn check_bytes(id: &[u8]) -> Result<(), String> {
    match std::str::from_utf8(id) {
        Ok(s) => check(s),
        Err(_) => Err("a record id is text (UTF-8)".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn the_rule_names_each_breach() {
        assert!(check("ok id").is_ok());
        assert!(check("caf\u{e9}").is_ok());
        assert!(check("").is_err());
        assert!(check("a\tb").is_err());
        assert!(check(" lead").unwrap_err().contains("start with a space"));
        assert!(check("trail ").unwrap_err().contains("end with a space"));
        assert!(check("nb\u{a0}").is_err());
        assert!(check("a\u{200b}b").is_err());
        assert!(check(&"x".repeat(4097)).is_err());
    }
}
