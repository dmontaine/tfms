// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The master key for the command-line tools: a file holding 64 hexadecimal digits (and
//! optionally a newline), mode 0600. A DEVELOPMENT CONVENIENCE: the installer will seal the real
//! master key with `systemd-creds` and the service will read it from there; a key file lying next
//! to its database protects nothing against someone who can read the directory.

use crypto::SecretKey;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The environment variable naming the master key file.
pub const ENV_KEY_FILE: &str = "TFMD_MASTER_KEY_FILE";

/// Where a master key came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A file named on the command line.
    Option(PathBuf),
    /// A file named by `TFMD_MASTER_KEY_FILE`.
    Environment(PathBuf),
    /// The file next to the database, which already existed.
    NextToDatabase(PathBuf),
    /// A file just made next to the database.
    Generated(PathBuf),
}

/// The system's description of an error, without Rust's " (os error N)" suffix.
pub fn reason(e: &std::io::Error) -> String {
    let full = e.to_string();
    match full.rfind(" (os error") {
        Some(i) => full[..i].to_string(),
        None => full,
    }
}

fn parse_hex(text: &[u8]) -> Option<SecretKey> {
    let t: Vec<u8> = text.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
    if t.len() != 64 {
        return None;
    }
    let mut raw = [0u8; 32];
    for (i, pair) in t.chunks(2).enumerate() {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        raw[i] = (hi * 16 + lo) as u8;
    }
    let k = SecretKey::from_bytes(&raw);
    crypto::wipe(&mut raw);
    Some(k)
}

/// Reads a master key file. Err is the message without the file name.
pub fn load(path: &Path) -> Result<SecretKey, String> {
    let mut f = std::fs::File::open(path).map_err(|e| reason(&e))?;
    let mode = f.metadata().map_err(|e| reason(&e))?.permissions().mode();
    if mode & 0o077 != 0 {
        return Err(format!("its mode is {:03o}: only its owner may have access to a key file", mode & 0o777));
    }
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).map_err(|e| reason(&e))?;
    let k = parse_hex(&buf);
    crypto::wipe(&mut buf);
    k.ok_or_else(|| "it does not hold 64 hexadecimal digits".to_string())
}

/// Makes a new master key file (mode 0600, refusing an existing one) and returns the key.
pub fn generate(path: &Path) -> Result<SecretKey, String> {
    let key = SecretKey::generate();
    let mut text = crypto::to_hex(key.as_bytes()).into_bytes();
    text.push(b'\n');
    let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).map_err(|e| reason(&e))?;
    let r = f.write_all(&text).and_then(|_| f.sync_all());
    crypto::wipe(&mut text);
    if let Err(e) = r {
        let _ = std::fs::remove_file(path);
        return Err(reason(&e));
    }
    Ok(key)
}

/// The key file next to a database named `base`: `<base>.master`.
pub fn next_to(base: &Path) -> PathBuf {
    let mut p = base.as_os_str().to_owned();
    p.push(".master");
    PathBuf::from(p)
}

/// What the binary installs at start-up (section 13 items 9 and 11): on an installed machine, with no key file named, the sealed
/// credential opened by root; `None` when this is not that case.  Every command that finds the master key through `resolve` reaches it.
pub type InstalledHook = fn() -> Option<Result<(SecretKey, Source), Unusable>>;

static INSTALLED: std::sync::OnceLock<InstalledHook> = std::sync::OnceLock::new();

/// Installs the hook (once; a second call is ignored).
pub fn install_resolver(hook: InstalledHook) {
    let _ = INSTALLED.set(hook);
}

/// Finds the master key: the `--key-file` option, else `TFMD_MASTER_KEY_FILE`, else the file
/// next to the database (made, when `make` is true and it is absent).
pub fn resolve(option: Option<&Path>, base: &Path, make: bool) -> Result<(SecretKey, Source), Unusable> {
    let fail = |path: PathBuf, reason: String, named: bool, made: bool| Unusable { path, reason, named, made };
    if let Some(p) = option {
        return load(p).map(|k| (k, Source::Option(p.to_path_buf()))).map_err(|m| fail(p.to_path_buf(), m, true, false));
    }
    if let Some(v) = std::env::var_os(ENV_KEY_FILE) {
        if !v.is_empty() {
            let p = PathBuf::from(v);
            return load(&p).map(|k| (k, Source::Environment(p.clone()))).map_err(|m| fail(p, m, true, false));
        }
    }
    if let Some(found) = INSTALLED.get().and_then(|hook| hook()) {
        return found;
    }
    let p = next_to(base);
    match std::fs::symlink_metadata(&p) {
        Ok(_) => load(&p).map(|k| (k, Source::NextToDatabase(p.clone()))).map_err(|m| fail(p, m, false, false)),
        Err(_) if make => generate(&p).map(|k| (k, Source::Generated(p.clone()))).map_err(|m| fail(p, m, false, true)),
        Err(e) => Err(fail(p, reason(&e), false, false)),
    }
}

/// Why no master key could be had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unusable {
    pub path: PathBuf,
    pub reason: String,
    /// The user named this file (option or environment variable).
    pub named: bool,
    /// The file was to be made and making it failed.
    pub made: bool,
}
