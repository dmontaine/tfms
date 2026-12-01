// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd --version`, `-V` and `version` print one line `tfmd X.Y.Z`, open nothing and exit 0; an extra argument is a usage error.

use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_tfmd");

fn is_version_line(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("tfmd ") else { return false };
    let mut parts = rest.split(|c: char| !c.is_ascii_digit()).take(3);
    (0..3).all(|_| parts.next().is_some_and(|p| !p.is_empty()))
}

#[test]
fn each_form_prints_one_version_line_and_nothing_else() {
    for form in ["--version", "-V", "version"] {
        let o = Command::new(BIN).arg(form).current_dir(std::env::temp_dir()).output().unwrap();
        assert_eq!(o.status.code(), Some(0), "{form}");
        assert!(o.stderr.is_empty(), "{form}: stderr is not empty");
        let out = String::from_utf8(o.stdout).unwrap();
        assert_eq!(out.lines().count(), 1, "{form}: {out:?}");
        assert!(out.ends_with('\n'), "{form}");
        assert!(is_version_line(out.trim_end()), "{form}: {out:?}");
        assert_eq!(out.trim_end(), format!("tfmd {}", env!("CARGO_PKG_VERSION")), "{form}");
    }
}

#[test]
fn an_extra_argument_is_a_usage_error() {
    for form in ["--version", "-V", "version"] {
        let o = Command::new(BIN).arg(form).arg("EXTRA").output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{form} EXTRA");
    }
}

#[test]
fn the_usage_text_names_version() {
    let o = Command::new(BIN).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stdout).contains("--version"));
}
