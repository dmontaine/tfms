// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Verifying a backup (backup design 1, "Verified when made, the way a restore will open it"): the backup's OWN key
//! file is unwrapped with the master key and the copy is opened with that - never with a key already in memory -
//! read-only and without making any file; the engine's and the cipher's integrity checks; `audit verify` on the
//! copy; the record count; the files hashed as read back from disk; the folder must hold exactly the listed files.
//!
//! The answer tells "could not be checked" (an i/o error, the master key not the one that opens the key file:
//! nothing is renamed) from "checked and wrong" (the folder is renamed `FAILED-STAMP`).

use super::manifest::{self, Manifest};
use super::names;
use super::{db_dir, lock, paths_in, BackupError, Kind};
use crypto::SecretKey;
use journal::archive::{self, Archive};
use journal::audit::{self, AuditJournal};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// What checking one backup folder found.
#[derive(Debug)]
pub enum Check {
    /// The manifest, its MAC, the folder's name, the sums, the files and their contents all hold.
    Verified(Manifest),
    /// The backup was made under a master key generation that is not the current one: only SHA256SUMS can be
    /// checked until its own recovery kit is brought (the state is never `FAILED`).  Holds the generation.
    NeedsKit(Manifest),
    /// Checked, and wrong: what is wrong.
    Wrong(String),
    /// Could not be checked: why.
    Unchecked(String),
}

impl Check {
    pub fn is_verified(&self) -> bool {
        matches!(self, Check::Verified(_))
    }
}

fn io_unchecked(what: &str, e: &std::io::Error) -> Check {
    Check::Unchecked(format!("{}: {}", what, crate::master::reason(e)))
}

/// Parses SHA256SUMS: `hex  name` lines.
pub(super) fn parse_sums(text: &str) -> Option<BTreeMap<String, String>> {
    let mut m = BTreeMap::new();
    for l in text.lines().filter(|l| !l.is_empty()) {
        let (h, n) = l.split_once("  ")?;
        if h.len() != 64 || !h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) || n.is_empty() || n.contains('/') {
            return None;
        }
        m.insert(n.to_string(), h.to_string());
    }
    Some(m)
}

/// Checks the backup folder `dir` of database `name`, which must be the backup stamped `expect_stamp` (the folder's
/// own name is not looked at: a backup in `STAMP.partial` and one named `FAILED-STAMP` are checked the same way).
/// `current_master_gen` is the generation of the master key now.
pub fn check_dir(dir: &Path, name: &str, expect_stamp: &str, master: &SecretKey, current_master_gen: u32) -> Check {
    check_inner(dir, name, expect_stamp, KeySource::Master(master), current_master_gen)
}

/// As `check_dir`, for an OPEN backup read on a machine whose master key is not the one it was made under: the key file
/// is the one built from the backup's `KEY` file (`restore::open_key_file`), so the master key is not looked at.
pub fn check_dir_given(dir: &Path, name: &str, expect_stamp: &str, kf: &crate::KeyFile) -> Check {
    check_inner(dir, name, expect_stamp, KeySource::Given(kf), 0)
}

/// Where the key of the backup's files comes from.
enum KeySource<'a> {
    /// The master key unwraps the backup's own `.key`.
    Master(&'a SecretKey),
    /// The key file was built from the backup's own clear `KEY` (an open backup).
    Given(&'a crate::KeyFile),
}

fn check_inner(dir: &Path, name: &str, expect_stamp: &str, source: KeySource<'_>, current_master_gen: u32) -> Check {
    // The manifest.
    let mtext = match std::fs::read_to_string(dir.join(super::MANIFEST_FILE)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Check::Wrong("there is no MANIFEST".into()),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => return Check::Wrong("the MANIFEST is not text".into()),
        Err(e) => return io_unchecked("the MANIFEST cannot be read", &e),
    };
    let read = match manifest::parse(&mtext) {
        Ok(r) => r,
        Err(m) => return Check::Wrong(m),
    };
    let man = read.manifest.clone();
    if man.db != name {
        return Check::Wrong(format!("the manifest is of database {}, not {}", man.db, name));
    }
    if man.stamp != expect_stamp {
        return Check::Wrong(format!("the folder's name is {} and the manifest's stamp is {}", expect_stamp, man.stamp));
    }
    // The folder holds exactly the listed files, the manifest and the sums.
    let mut present = BTreeMap::new();
    match std::fs::read_dir(dir) {
        Ok(rd) => {
            for e in rd {
                match e {
                    Ok(e) => {
                        let ft = match e.file_type() {
                            Ok(t) => t,
                            Err(err) => return io_unchecked("the folder cannot be read", &err),
                        };
                        present.insert(e.file_name().to_string_lossy().into_owned(), ft.is_file());
                    }
                    Err(err) => return io_unchecked("the folder cannot be read", &err),
                }
            }
        }
        Err(e) => return io_unchecked("the folder cannot be read", &e),
    }
    let mut expected: Vec<String> = man.files.iter().map(|f| f.name.clone()).collect();
    expected.push(super::MANIFEST_FILE.to_string());
    expected.push(super::SUMS_FILE.to_string());
    expected.sort();
    let found: Vec<String> = present.keys().cloned().collect();
    if found != expected {
        let extra: Vec<&String> = found.iter().filter(|f| !expected.contains(f)).collect();
        let missing: Vec<&String> = expected.iter().filter(|f| !found.contains(f)).collect();
        return Check::Wrong(format!(
            "the folder does not hold exactly the files the manifest lists{}{}",
            if missing.is_empty() { String::new() } else { format!("; missing: {}", missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")) },
            if extra.is_empty() { String::new() } else { format!("; not listed: {}", extra.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")) }
        ));
    }
    if let Some((n, _)) = present.iter().find(|(_, is_file)| !**is_file) {
        return Check::Wrong(format!("{} is not a plain file", n));
    }
    // SHA256SUMS against the files as they are on disk (and the manifest's copy of the same sums).
    let sums_text = match std::fs::read_to_string(dir.join(super::SUMS_FILE)) {
        Ok(t) => t,
        Err(e) => return io_unchecked("SHA256SUMS cannot be read", &e),
    };
    let Some(sums) = parse_sums(&sums_text) else { return Check::Wrong("SHA256SUMS is not a list of sums".into()) };
    let mut listed: Vec<&String> = sums.keys().collect();
    listed.sort();
    let mut want: Vec<String> = man.files.iter().map(|f| f.name.clone()).collect();
    want.push(super::MANIFEST_FILE.to_string());
    want.sort();
    if listed != want.iter().collect::<Vec<_>>() {
        return Check::Wrong("SHA256SUMS does not list the files of the backup".into());
    }
    for n in &want {
        let (sha, size) = match super::sha::file_digest(&dir.join(n)) {
            Ok(x) => x,
            Err(e) => return io_unchecked(&format!("{} cannot be read", n), &e),
        };
        if sums.get(n) != Some(&sha) {
            return Check::Wrong(format!("{} is not as SHA256SUMS says (its sum differs)", n));
        }
        if let Some(f) = man.files.iter().find(|f| &f.name == n) {
            if f.sha256 != sha || f.size != size {
                return Check::Wrong(format!("{} is not as the manifest says (its size or sum differs)", n));
            }
        }
    }
    let paths = paths_in(dir, name);
    let kf = match source {
        KeySource::Master(master) => {
            // A backup of an earlier master key generation is checked by its sums alone.
            // (K19 / K21: one of an earlier master whose kit is held is read with the master its own lock gives)
            let Some(own) = super::oldmaster::master_of(&man, master) else { return Check::NeedsKit(man) };
            if man.master_id == crate::keyfile::fingerprint_text(&crate::keyfile::fingerprint(master)) && man.master_gen != current_master_gen {
                return Check::NeedsKit(man);
            }
            // The key file: the backup's OWN, unwrapped with the master key.
            let kf = match crate::keyfile::read_any(&paths, &own) {
                Ok(crate::keyfile::Read::V2(k)) => *k,
                Ok(crate::keyfile::Read::V1 { .. }) => return Check::Wrong("the backup's key file is of version 1".into()),
                Err(crate::Error::KeyFile(m)) if m.contains("master key") => return Check::Unchecked(format!("the master key does not open the backup's key file: {}", m)),
                Err(crate::Error::KeyFile(m)) => return Check::Wrong(format!("the backup's key file: {}", m)),
                Err(crate::Error::Io(m)) => return Check::Unchecked(format!("the backup's key file cannot be read: {}", m)),
                Err(e) => return Check::Wrong(format!("the backup's key file: {}", e)),
            };
            if (kf.master_gen, kf.db_key_gen(), kf.field_root_gen()) != (man.master_gen, man.db_key_gen, man.field_root_gen) {
                return Check::Wrong("the generations of the backup's key file are not the manifest's".into());
            }
            kf
        }
        KeySource::Given(k) => {
            if (k.db_key_gen(), k.field_root_gen()) != (man.db_key_gen, man.field_root_gen) {
                return Check::Wrong("the generations of the backup's KEY file are not the manifest's".into());
            }
            k.clone()
        }
    };
    if kf.db_id != man.db_id {
        return Check::Wrong("the backup's key file names another database than the manifest".into());
    }
    let db_key = kf.db_key.key().clone();
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    if man.db_key_id != manifest::key_id(&db_key, "tfmd database key id v1") {
        return Check::Wrong("the manifest names another database key than the backup's key file holds".into());
    }
    // The MAC: the manifest is the maker's and nothing in it was changed.
    if !read.mac_holds(&db_key) {
        return Check::Wrong("the manifest's MAC does not hold (the manifest was changed, or it was not made with this database's key)".into());
    }
    // The segment of the archive.
    let hexhash = |h: [u8; 32]| crypto::to_hex(&h);
    let hdr = match archive::read_header(&paths.archive) {
        Ok(h) => h,
        Err(e) => return Check::Wrong(format!("the archive segment: {}", e)),
    };
    if hdr.db_id != man.db_id || hdr.key_gen != man.db_key_gen || hdr.base_seq != man.segment_base || hexhash(hdr.base_hash) != man.segment_base_hash {
        return Check::Wrong("the archive segment's header is not the manifest's (database, key generation, base)".into());
    }
    let seg = match Archive::open_read_only(&paths.archive, &db_key) {
        Ok(a) => a,
        Err(e) => return Check::Wrong(format!("the archive segment does not authenticate: {}", e)),
    };
    let pos = seg.position();
    if pos.seq != man.position || hexhash(pos.hash) != man.chain_hash || pos.seq - pos.base_seq != man.segment_frames {
        return Check::Wrong(format!("the archive segment ends at frame {} (chain hash {}) and the manifest says frame {} (chain hash {})", pos.seq, hexhash(pos.hash), man.position, man.chain_hash));
    }
    // The data file, opened as a restore will: read-only, nothing made beside it.
    let data = match store::ReadOnlyStore::open(&paths.data, &db_key) {
        Ok(s) => s,
        Err(store::Error::Io(m)) => return Check::Unchecked(format!("the data file cannot be read: {}", m)),
        Err(e) => return Check::Wrong(format!("the data file does not open with the backup's own key: {}", e)),
    };
    {
        let f = data.file();
        match f.format() {
            Ok(n) if n == man.data_format => {}
            Ok(n) => return Check::Wrong(format!("the data file is in storage format {} and the manifest says {}", n, man.data_format)),
            Err(e) => return Check::Wrong(format!("the data file: {}", e)),
        }
        match f.integrity_problems() {
            Ok(p) if p.is_empty() => {}
            Ok(p) => return Check::Wrong(format!("the data file fails its integrity check: {}", p.iter().take(3).cloned().collect::<Vec<_>>().join("; "))),
            Err(store::Error::Io(m)) => return Check::Unchecked(format!("the data file cannot be checked: {}", m)),
            Err(e) => return Check::Wrong(format!("the data file fails its integrity check: {}", e)),
        }
        match records_checks(&f, &man) {
            Ok(()) => {}
            Err(c) => return c,
        }
    }
    // The audit file: the chain, the count and the head the manifest says.
    let afile = match store::ReadOnlyStore::open(&paths.audit, &audit::file_key(&db_key)) {
        Ok(s) => s,
        Err(store::Error::Io(m)) => return Check::Unchecked(format!("the audit file cannot be read: {}", m)),
        Err(e) => return Check::Wrong(format!("the audit file does not open with the backup's own key: {}", e)),
    };
    match afile.file().integrity_problems() {
        Ok(p) if p.is_empty() => {}
        Ok(p) => return Check::Wrong(format!("the audit file fails its integrity check: {}", p.iter().take(3).cloned().collect::<Vec<_>>().join("; "))),
        Err(e) => return Check::Wrong(format!("the audit file fails its integrity check: {}", e)),
    }
    let journal = match AuditJournal::with_store(Arc::new(afile)) {
        Ok(j) => j,
        Err(e) => return Check::Wrong(format!("the audit file: {}", e)),
    };
    match journal.verify() {
        Ok(v) if v.entries == man.audit_count && hexhash(v.head) == man.audit_head => {}
        Ok(v) => return Check::Wrong(format!("the audit trail holds {} entries ending {} and the manifest says {} ending {}", v.entries, hexhash(v.head), man.audit_count, man.audit_head)),
        Err(audit::VerifyError::Store(store::Error::Io(m))) => return Check::Unchecked(format!("the audit file cannot be read: {}", m)),
        Err(e) => return Check::Wrong(format!("audit verify fails on the copy: {}", e)),
    }
    // An open backup holds the key it says it holds.
    if man.security == "open" {
        match std::fs::read_to_string(dir.join(super::OPEN_KEY_FILE)) {
            Ok(t) if t.lines().any(|l| l == format!("database_key={}", crypto::to_hex(db_key.as_bytes()))) && t.lines().any(|l| l == format!("db_id={}", man.db_id)) => {}
            Ok(_) => return Check::Wrong("the KEY file of an open backup is not this database's key".into()),
            Err(e) => return io_unchecked("the KEY file cannot be read", &e),
        }
    } else if man.security != "sealed" {
        return Check::Wrong(format!("the manifest's security is {}, which is neither sealed nor open", man.security));
    }
    Check::Verified(man)
}

/// The data file's own record of its position and id, and its record count, against the manifest.
fn records_checks(f: &store::RawFile, man: &Manifest) -> Result<(), Check> {
    let wrong = |m: String| Check::Wrong(m);
    let state = f
        .get(store::ks::JOURNAL_STATE, archive::SEQ_KEY)
        .map_err(|e| wrong(format!("the data file: {}", e)))?
        .map(|v| <[u8; 8]>::try_from(v.as_slice()).map(u64::from_be_bytes).map_err(|_| wrong("the data file's archive position is damaged".into())))
        .transpose()?
        .unwrap_or(0);
    if state != man.state_position {
        return Err(wrong(format!("the data file states its own position as {} and the manifest says {}", state, man.state_position)));
    }
    if state > man.position {
        return Err(wrong(format!("the data file stands at frame {}, past the archive segment's {}", state, man.position)));
    }
    match f.get(store::ks::DB_ID, crate::DB_ID_KEY).map_err(|e| wrong(format!("the data file: {}", e)))? {
        Some(id) if id == man.db_id.as_bytes() => {}
        None => {}
        Some(_) => return Err(wrong("the data file records another database id than the manifest".into())),
    }
    let records = super::make::records_of_file(f).map_err(|e| wrong(format!("the data file: {}", e)))?;
    if records != man.records {
        return Err(wrong(format!("the data file holds {} records and the manifest says {}", records, man.records)));
    }
    Ok(())
}

/// What `verify_folder` did about a backup.
#[derive(Debug)]
pub enum Outcome {
    /// Verified (the stamp, and the folder's name afterwards: a `FAILED-` folder that verifies gets its name back).
    Verified { stamp: String, renamed_back: bool },
    NeedsKit { stamp: String, generation: u32 },
    /// Wrong: the folder is now `FAILED-STAMP` (when it was not already).
    Failed { stamp: String, why: String },
    /// Could not be checked: nothing was renamed.
    Unchecked { stamp: String, why: String },
}

/// Verifies the backup `stamp` of `name` in `root`, and renames what is wrong `FAILED-STAMP` and what was
/// `FAILED-` and now verifies back to `STAMP`.  Takes the database's lock.
pub fn verify_folder(root: &Path, name: &str, stamp: &str, master: &SecretKey, current_master_gen: u32) -> Result<Outcome, BackupError> {
    if !names::valid_db_name(name) {
        return Err(BackupError::new(Kind::NotFound, format!("{} is not a database name", name)));
    }
    if !names::valid_stamp(stamp) {
        return Err(BackupError::new(Kind::NotFound, format!("{} is not a backup stamp (YYYYMMDD-HHMMSS)", stamp)));
    }
    let _lock = lock(root, name)?;
    let ndir = db_dir(root, name);
    let plain = ndir.join(stamp);
    let failed = ndir.join(format!("{}{}", names::FAILED_PREFIX, stamp));
    let (dir, was_failed) = if plain.is_dir() {
        (plain.clone(), false)
    } else if failed.is_dir() {
        (failed.clone(), true)
    } else {
        return Err(BackupError::new(Kind::NotFound, format!("there is no backup {} of {}", stamp, name)));
    };
    let rename = |from: &Path, to: &Path| -> Result<(), BackupError> {
        // A 0500 folder is renamed within its parent: that needs the parent's write permission only.
        std::fs::rename(from, to)?;
        super::make::sync_dir(&ndir)?;
        Ok(())
    };
    Ok(match check_dir(&dir, name, stamp, master, current_master_gen) {
        Check::Verified(_) => {
            if was_failed {
                rename(&failed, &plain)?;
            }
            Outcome::Verified { stamp: stamp.to_string(), renamed_back: was_failed }
        }
        Check::NeedsKit(m) => Outcome::NeedsKit { stamp: stamp.to_string(), generation: m.kit_number() },
        Check::Wrong(why) => {
            if !was_failed {
                rename(&plain, &failed)?;
            }
            Outcome::Failed { stamp: stamp.to_string(), why }
        }
        Check::Unchecked(why) => Outcome::Unchecked { stamp: stamp.to_string(), why },
    })
}
