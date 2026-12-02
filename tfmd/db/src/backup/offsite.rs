// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Off-site copies (backups stage 6; `cleanroom/shared/backup-stage6-names.md` rows 56-114 and 124-128): the marker that tells a mounted
//! disk from one that is not, and the copy of one verified backup into `FOLDER/NAME/STAMP/` - made in `STAMP.partial`, every file
//! created exclusively with no link followed, fsynced, read back and compared, then renamed.  This module trusts nothing already in the
//! folder: what counts as "a copy of ours" is the LEDGER the system database keeps (`auth::offsite`), never a name or a manifest here.

use super::list::Entry;
use super::sha::file_digest;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The marker file at the top of an initialised folder.
// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
pub const MARKER: &str = "TFMD-OFFSITE";
const O_DIRECTORY: i32 = 0o200000;
const O_NOFOLLOW: i32 = 0o400000;
const O_CLOEXEC: i32 = 0o2000000;
/// What a copy keeps free beyond its files (row 89).
pub const MARGIN_BYTES: u64 = 1024 * 1024;

pub fn marker_text(id: &str) -> String {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    format!("tfmd-offsite/1\nid {}\n", id)
}

/// A fresh folder id: 32 lower-case hexadecimal characters from the system's random source.
pub fn new_id() -> String {
    crypto::to_hex(&crypto::random_bytes(16))
}

fn sync_dir(dir: &Path) {
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
}

/// Writes the marker: created exclusively, no link followed, 0600 requested, fsynced.
pub fn write_marker(folder: &Path, id: &str) -> Result<(), String> {
    let p = folder.join(MARKER);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(O_NOFOLLOW | O_CLOEXEC).open(&p).map_err(|e| format!("{}: {}", p.display(), crate::master::reason(&e)))?;
    f.write_all(marker_text(id).as_bytes()).and_then(|_| f.sync_all()).map_err(|e| {
        let _ = std::fs::remove_file(&p);
        format!("{}: {}", p.display(), crate::master::reason(&e))
    })?;
    sync_dir(folder);
    Ok(())
}

/// The id in the folder's marker: the marker must be present, a regular file (never a link), of the two exact lines.  Anything else is
/// "not mounted" (the sentence says what).
pub fn read_marker(folder: &Path) -> Result<String, String> {
    let p = folder.join(MARKER);
    let not = |why: &str| format!("the off-site folder {} is not mounted ({})", folder.display(), why);
    let md = std::fs::symlink_metadata(folder).map_err(|e| not(&crate::master::reason(&e)))?;
    if !md.is_dir() {
        return Err(not("it is not a folder"));
    }
    let md = std::fs::symlink_metadata(&p).map_err(|_| not("its marker file is missing"))?;
    if !md.file_type().is_file() {
        return Err(not("its marker is not a regular file"));
    }
    let mut f = std::fs::OpenOptions::new().read(true).custom_flags(O_NOFOLLOW | O_CLOEXEC).open(&p).map_err(|e| not(&crate::master::reason(&e)))?;
    let mut t = String::new();
    Read::take(&mut f, 256).read_to_string(&mut t).map_err(|_| not("its marker cannot be read"))?;
    let mut lines = t.split('\n');
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    if lines.next() != Some("tfmd-offsite/1") {
        return Err(not("its marker is not a WebMV marker"));
    }
    let id = lines.next().and_then(|l| l.strip_prefix("id ")).unwrap_or("");
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) || lines.next() != Some("") || lines.next().is_some() {
        return Err(not("its marker is not a WebMV marker"));
    }
    Ok(id.to_string())
}

/// What `copy_backup` made.
pub struct Copied {
    pub bytes: u64,
    /// SHA-256 (hex) of the copy's `MANIFEST`: what the ledger records.
    pub manifest_sha: String,
}

/// SHA-256 (hex) of the `MANIFEST` of a backup folder.
pub fn manifest_sha(dir: &Path) -> Option<String> {
    file_digest(&dir.join(super::MANIFEST_FILE)).ok().map(|(h, _)| h)
}

/// The names of the regular files of a folder (a link, a directory or anything else is an `Err` naming it), sorted.
fn files_of(dir: &Path) -> Result<Vec<String>, String> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {}", dir.display(), crate::master::reason(&e)))?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        match std::fs::symlink_metadata(e.path()) {
            Ok(m) if m.file_type().is_file() => v.push(name),
            _ => return Err(format!("{} holds {}, which is not a plain file", dir.display(), name)),
        }
    }
    v.sort();
    Ok(v)
}

/// The far copy holds exactly the local backup's files with the same SHA-256 each.
pub fn compare_copy(local: &Path, far: &Path) -> Result<(), String> {
    let (a, b) = (files_of(local)?, files_of(far)?);
    if a != b {
        let missing: Vec<&String> = a.iter().filter(|n| !b.contains(n)).collect();
        let extra: Vec<&String> = b.iter().filter(|n| !a.contains(n)).collect();
        return Err(format!("the files differ: {} is missing, {} is not in the local backup", missing.first().map(|s| s.as_str()).unwrap_or("(none)"), extra.first().map(|s| s.as_str()).unwrap_or("(none)")));
    }
    for n in &a {
        let x = file_digest(&local.join(n)).map_err(|e| format!("{}: {}", n, crate::master::reason(&e)))?;
        let y = file_digest(&far.join(n)).map_err(|e| format!("{}: {}", n, crate::master::reason(&e)))?;
        if x.0 != y.0 {
            return Err(format!("{} differs", n));
        }
    }
    Ok(())
}

/// A copy holds together on its own: every file `SHA256SUMS` lists is there with that SHA-256, and no other file is (the detail names it).
pub fn check_copy(far: &Path) -> Result<(), String> {
    let files = files_of(far)?;
    let text = std::fs::read_to_string(far.join(super::SUMS_FILE)).map_err(|e| format!("{}: {}", super::SUMS_FILE, crate::master::reason(&e)))?;
    let mut listed: Vec<&str> = Vec::new();
    for l in text.lines().filter(|l| !l.is_empty()) {
        let (h, n) = l.split_once("  ").ok_or_else(|| format!("{} is not a list of sums", super::SUMS_FILE))?;
        if !files.iter().any(|f| f == n) {
            return Err(format!("{} is listed and missing", n));
        }
        let (got, _) = file_digest(&far.join(n)).map_err(|e| format!("{}: {}", n, crate::master::reason(&e)))?;
        if got != h {
            return Err(format!("{} differs from {}", n, super::SUMS_FILE));
        }
        listed.push(n);
    }
    if let Some(extra) = files.iter().find(|f| f.as_str() != super::SUMS_FILE && !listed.contains(&f.as_str())) {
        return Err(format!("{} is in the folder and is not listed", extra));
    }
    Ok(())
}

/// Removes a copy's folder (flat: files only) by descriptor: the directory is opened with no link followed and its entries are unlinked
/// through that descriptor, never crossing a link or a device; anything that is not a plain file inside it stops the removal.
pub fn remove_copy(dir: &Path) -> Result<(), String> {
    let md = std::fs::symlink_metadata(dir).map_err(|e| format!("{}: {}", dir.display(), crate::master::reason(&e)))?;
    if !md.is_dir() {
        return Err(format!("{} is not a real folder", dir.display()));
    }
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    let d = std::fs::OpenOptions::new().read(true).custom_flags(O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC).open(dir).map_err(|e| format!("{}: {}", dir.display(), crate::master::reason(&e)))?;
    let dm = d.metadata().map_err(|e| format!("{}: {}", dir.display(), crate::master::reason(&e)))?;
    if dm.ino() != md.ino() || dm.dev() != md.dev() {
        return Err(format!("{} changed while it was being opened", dir.display()));
    }
    let via = PathBuf::from(format!("/proc/self/fd/{}", std::os::unix::io::AsRawFd::as_raw_fd(&d)));
    for e in std::fs::read_dir(&via).map_err(|e| format!("{}: {}", dir.display(), crate::master::reason(&e)))?.flatten() {
        let p = via.join(e.file_name());
        let m = std::fs::symlink_metadata(&p).map_err(|e| format!("{}: {}", dir.display(), crate::master::reason(&e)))?;
        if m.is_dir() || m.dev() != dm.dev() {
            return Err(format!("{} holds {}, which is not a plain file: left alone", dir.display(), e.file_name().to_string_lossy()));
        }
        std::fs::remove_file(&p).map_err(|e| format!("{}: {}", dir.display(), crate::master::reason(&e)))?;
    }
    drop(d);
    std::fs::remove_dir(dir).map_err(|e| format!("{}: {}", dir.display(), crate::master::reason(&e)))
}

/// Copies the verified backup `e` into `folder/NAME/STAMP/`.  `Ok(None)`: it is there already and equal (present).  `Err`: why the copy
/// is `failed` (nothing in the folder is overwritten or removed but this run's own `.partial`, and a leftover real-directory `.partial`).
/// `free_hook` replaces the far side's free space (the test hook, row 89).
pub fn copy_backup(folder: &Path, e: &Entry, free_hook: Option<u64>) -> Result<Option<Copied>, String> {
    let name_dir = folder.join(&e.db);
    // case-folding: an entry equal to NAME ignoring case but not exactly would be merged by a case-folding file system
    if let Ok(rd) = std::fs::read_dir(folder) {
        for x in rd.flatten() {
            let n = x.file_name().to_string_lossy().to_string();
            if n != e.db && n.eq_ignore_ascii_case(&e.db) {
                return Err(format!("{} and {} differ only in case: a case-folding file system would merge them", n, e.db));
            }
        }
    }
    match std::fs::symlink_metadata(&name_dir) {
        Ok(m) if m.is_dir() => {}
        Ok(m) if m.file_type().is_symlink() => return Err(format!("{} is a link: nothing is made under it", name_dir.display())),
        Ok(_) => return Err(format!("{} is not a folder", name_dir.display())),
        Err(_) => {
            std::fs::create_dir(&name_dir).map_err(|er| format!("{}: {}", name_dir.display(), crate::master::reason(&er)))?;
            let _ = std::fs::set_permissions(&name_dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    let fin = name_dir.join(&e.stamp);
    match std::fs::symlink_metadata(&fin) {
        Ok(m) if m.is_dir() => {
            return match compare_copy(&e.dir, &fin) {
                Ok(()) => Ok(None),
                Err(why) => Err(format!("{} is in the folder already and {}", fin.display(), why)),
            };
        }
        Ok(_) => return Err(format!("{} is in the folder and is a link or a file, not a copy", fin.display())),
        Err(_) => {}
    }
    let part = name_dir.join(format!("{}{}", e.stamp, super::names::PARTIAL_SUFFIX));
    match std::fs::symlink_metadata(&part) {
        Ok(m) if m.is_dir() => remove_copy(&part).map_err(|why| format!("a leftover {} could not be removed: {}", part.display(), why))?,
        Ok(_) => return Err(format!("{} is a link or a file named like a leftover: left alone", part.display())),
        Err(_) => {}
    }
    let names = files_of(&e.dir)?;
    let mut needed = MARGIN_BYTES;
    for n in &names {
        needed += std::fs::metadata(e.dir.join(n)).map(|m| m.len()).unwrap_or(0);
    }
    let free = free_hook.or_else(|| oslayer::free_bytes(folder));
    if let Some(f) = free {
        if f < needed {
            return Err(format!("not enough room in the off-site folder: {} bytes are needed and {} are free", needed, f));
        }
    }
    std::fs::create_dir(&part).map_err(|er| format!("{}: {}", part.display(), crate::master::reason(&er)))?;
    let r = (|| -> Result<u64, String> {
        let d = std::fs::OpenOptions::new().read(true).custom_flags(O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC).open(&part).map_err(|er| format!("{}: {}", part.display(), crate::master::reason(&er)))?;
        let via = PathBuf::from(format!("/proc/self/fd/{}", std::os::unix::io::AsRawFd::as_raw_fd(&d)));
        let mut bytes = 0u64;
        for n in &names {
            let mut src = std::fs::File::open(e.dir.join(n)).map_err(|er| format!("{}: {}", n, crate::master::reason(&er)))?;
            let mut dst = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o400).custom_flags(O_NOFOLLOW | O_CLOEXEC).open(via.join(n)).map_err(|er| format!("{}: {}", n, crate::master::reason(&er)))?;
            bytes += std::io::copy(&mut src, &mut dst).map_err(|er| format!("{}: {}", n, crate::master::reason(&er)))?;
            dst.sync_all().map_err(|er| format!("{}: {}", n, crate::master::reason(&er)))?;
        }
        d.sync_all().map_err(|er| format!("{}: {}", part.display(), crate::master::reason(&er)))?;
        // read back from the folder and compare, then the copy must hold together on its own
        compare_copy(&e.dir, &part).map_err(|why| format!("the copy did not read back as the backup: {}", why))?;
        check_copy(&part).map_err(|why| format!("the copy did not read back: {}", why))?;
        Ok(bytes)
    })();
    let bytes = match r {
        Ok(b) => b,
        Err(why) => {
            let _ = remove_copy(&part);
            return Err(why);
        }
    };
    if let Err(er) = std::fs::rename(&part, &fin) {
        let _ = remove_copy(&part);
        return Err(format!("{}: {}", fin.display(), crate::master::reason(&er)));
    }
    let _ = std::fs::set_permissions(&fin, std::fs::Permissions::from_mode(0o500));
    sync_dir(&name_dir);
    sync_dir(folder);
    let sha = manifest_sha(&fin).ok_or_else(|| format!("{}: the copy's MANIFEST cannot be read", fin.display()))?;
    Ok(Some(Copied { bytes, manifest_sha: sha }))
}

/// Removes the far copy `folder/NAME/STAMP` (only a strict STAMP name is ever given here).
pub fn remove_stamp(folder: &Path, db: &str, stamp: &str) -> Result<(), String> {
    if !super::names::valid_stamp(stamp) || !super::names::valid_db_name(db) {
        return Err("not a copy's name".to_string());
    }
    let d = folder.join(db);
    match std::fs::symlink_metadata(&d) {
        Ok(m) if m.is_dir() => {}
        _ => return Err(format!("{} is not a real folder", d.display())),
    }
    remove_copy(&d.join(stamp))?;
    sync_dir(&d);
    Ok(())
}

/// The strict stamp-named folders of `folder/NAME/` (never a `.partial`, a file or a link), sorted.
pub fn stamps_in(folder: &Path, db: &str) -> Vec<String> {
    let d = folder.join(db);
    let mut v = Vec::new();
    if !std::fs::symlink_metadata(&d).map(|m| m.is_dir()).unwrap_or(false) {
        return v;
    }
    if let Ok(rd) = std::fs::read_dir(&d) {
        for x in rd.flatten() {
            let n = x.file_name().to_string_lossy().to_string();
            if super::names::valid_stamp(&n) && std::fs::symlink_metadata(x.path()).map(|m| m.is_dir()).unwrap_or(false) {
                v.push(n);
            }
        }
    }
    v.sort();
    v
}

/// The database folders of `folder` (real directories with a valid database name; the marker and anything else are ignored).
pub fn databases_in(folder: &Path) -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(folder) {
        for x in rd.flatten() {
            let n = x.file_name().to_string_lossy().to_string();
            if super::names::valid_db_name(&n) && std::fs::symlink_metadata(x.path()).map(|m| m.is_dir()).unwrap_or(false) {
                v.push(n);
            }
        }
    }
    v.sort();
    v
}
