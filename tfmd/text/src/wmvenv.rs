// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Environment variables of WebMV (RN16): every one is `WMV_*`.  A variable of the OLD name (`TFMD_*`) that is set while the
//! new one is not is an ERROR that names the new one - never silently ignored, never silently honoured.

use std::ffi::OsString;

/// The old name of a `WMV_*` variable (the project was called "tfmd").
fn old_name(new: &str) -> String {
    format!("TFMD_{}", new.strip_prefix("WMV_").unwrap_or(new))
}

/// The value of the variable `new` (a `WMV_*` name), as the operating system holds it.  When `new` is not set but its
/// old `TFMD_*` name is, the process says so on standard error and ends with status 2.
pub fn var_os(new: &str) -> Option<OsString> {
    if let Some(v) = std::env::var_os(new) {
        return Some(v);
    }
    let old = old_name(new);
    if std::env::var_os(&old).is_some() {
        eprintln!("wmv: the environment variable {} is no longer read: it is now {} (set that instead)", old, new);
        std::process::exit(2);
    }
    None
}

/// As [`var_os`], for a value that is text; a value that is not valid text is "not set".
pub fn var(new: &str) -> Option<String> {
    var_os(new).and_then(|v| v.into_string().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_name_is_read() {
        std::env::set_var("WMV_UNIT_TEST_ENV_A", "x");
        assert_eq!(var("WMV_UNIT_TEST_ENV_A").as_deref(), Some("x"));
        assert_eq!(var("WMV_UNIT_TEST_ENV_UNSET_B"), None);
    }

    #[test]
    fn old_name_maps() {
        assert_eq!(old_name("WMV_TOKEN"), "TFMD_TOKEN");
    }
}
