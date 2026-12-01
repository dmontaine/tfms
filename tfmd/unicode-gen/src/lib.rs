// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `unicode-gen`: writes the pinned Unicode tables of the `text` crate (E2b).
//!
//! Run by hand (`cargo run -p unicode-gen --release`), never by a build script: the generated
//! files in `text/src/tables/` are checked in, so a build does not need the Unicode data.
//! The input is the Unicode 17.0.0 data pinned in the repository
//! (`thirdparty/unicode/ucd-17.0.0`, see `pinned_ucd_dir`); the output is
//! deterministic, so a re-run produces byte-identical files.  An upgrade of the Unicode version
//! is a recorded event (it changes index order, design section 2).

pub mod gen;
pub mod sha256;
pub mod ucd;

use std::path::Path;

/// Generate every table file from the data directory.
pub fn generate(ucd_dir: &Path) -> Result<Vec<ucd::Out>, String> {
    let u = ucd::Ucd::new(ucd_dir);
    let udl = u.load("UnicodeData.txt")?;
    let ud = ucd::parse_unicode_data(&udl)?;
    Ok(vec![
        gen::normalization(&u, &ud)?,
        gen::casefold(&u)?,
        gen::collation(&u, &ud)?,
        gen::width(&u, &ud)?,
        gen::graphemes(&u)?,
        gen::invisible(&u, &ud)?,
        gen::assigned(&u, &ud)?,
    ])
}

/// The pinned Unicode 17.0.0 data: `thirdparty/unicode/ucd-17.0.0` in the repository.
pub fn pinned_ucd_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../thirdparty/unicode/ucd-17.0.0")
}

/// The default output directory: `text/src/tables` next to this crate.
pub fn default_out_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../text/src/tables")
}

/// Write the generated files into `dir`.
pub fn write_all(outs: &[ucd::Out], dir: &Path) -> Result<(), String> {
    for o in outs {
        let p = dir.join(&o.name);
        std::fs::write(&p, o.render()).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
    }
    Ok(())
}
