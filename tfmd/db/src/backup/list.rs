// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! What is in the backups folder.  A backup is `verified` only when its manifest is there, its MAC holds and the
//! folder's name equals the manifest's stamp ("newest" is the highest archive position on the database's current
//! line, never the latest name).  `list` looks at the manifest and its MAC (cheap); `verify` opens the files.

use super::manifest::{self, Manifest};
use super::names;
use super::{db_dir, paths_in};
use crypto::SecretKey;
use std::path::{Path, PathBuf};

/// The state of one folder of a database's backups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Manifest present, MAC holds, folder name equals the stamp.
    Verified,
    /// Checked and found wrong (`FAILED-STAMP`): never counted, never used.
    Failed,
    /// Made under an earlier master key generation: only SHA256SUMS can be checked without its kit (`needs kit G`).
    NeedsKit(u32),
    /// A folder whose manifest is missing, unreadable, whose MAC does not hold or whose name is not its stamp
    /// (the reason), or whose MAC could not be checked.
    Unverified(String),
}

impl State {
    /// The word shown: `verified`, `FAILED`, `needs kit 1`, `unverified`.
    pub fn word(&self) -> String {
        match self {
            State::Verified => "verified".to_string(),
            State::Failed => "FAILED".to_string(),
            State::NeedsKit(g) => format!("needs kit {}", g),
            State::Unverified(_) => "unverified".to_string(),
        }
    }
}

/// One folder of `backups/NAME/`.
#[derive(Debug, Clone)]
pub struct Entry {
    pub db: String,
    /// The STAMP the folder is for (the part after `FAILED-`).
    pub stamp: String,
    /// The folder's own name.
    pub folder: String,
    pub dir: PathBuf,
    pub state: State,
    pub manifest: Manifest,
    /// The folder's total size in bytes (its files').
    pub bytes: u64,
    /// On a line that is not the database's current one or an ancestor of it (or past the position the line forked
    /// at): kept by its days, never counted, never used by a restore (backup design 8a S3).
    pub abandoned: bool,
}

impl Entry {
    pub fn security(&self) -> &str {
        &self.manifest.security
    }
    pub fn created_ms(&self) -> u64 {
        self.manifest.created_ms
    }
}

fn folder_bytes(dir: &Path) -> u64 {
    std::fs::read_dir(dir).map(|rd| rd.flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()).unwrap_or(0)
}

/// Classifies one folder; None when its name is not a backup folder's, or it holds no readable manifest and so
/// has nothing to list (a folder with no manifest is `Unverified` with a manifest made of what the name says).
fn classify(root: &Path, name: &str, folder: &str, master: Option<&SecretKey>) -> Option<Entry> {
    let (failed, stamp) = names::parse_folder(folder)?;
    let dir = db_dir(root, name).join(folder);
    if !dir.is_dir() {
        return None;
    }
    let bytes = folder_bytes(&dir);
    let unverified = |why: &str| {
        // what the name says, so the folder is listed
        let created_ms = names::secs_of_stamp(stamp).map_or(0, |s| s as u64 * 1000);
        let manifest = Manifest {
            db: name.to_string(),
            db_id: String::new(),
            stamp: stamp.to_string(),
            created_ms,
            tfmd_version: String::new(),
            data_format: 0,
            archive_magic: String::new(),
            cipher: Vec::new(),
            position: 0,
            chain_hash: String::new(),
            state_position: 0,
            segment_base: 0,
            segment_base_hash: String::new(),
            segment_frames: 0,
            line: 0,
            parent_line: None,
            fork_position: None,
            audit_count: 0,
            audit_head: String::new(),
            records: 0,
            master_id: String::new(),
            db_key_id: String::new(),
            master_gen: 0,
            db_key_gen: 0,
            field_root_gen: 0,
            kind: String::new(),
            base: String::new(),
            security: String::new(),
            files: Vec::new(),
            erasure_ledger: None,
            recovery: None,
            extra: Vec::new(),
        };
        Some(Entry { db: name.to_string(), stamp: stamp.to_string(), folder: folder.to_string(), dir: dir.clone(), state: if failed { State::Failed } else { State::Unverified(why.to_string()) }, manifest, bytes, abandoned: false })
    };
    let text = match std::fs::read_to_string(dir.join(super::MANIFEST_FILE)) {
        Ok(t) => t,
        Err(_) => return unverified("there is no readable MANIFEST"),
    };
    let read = match manifest::parse(&text) {
        Ok(r) => r,
        Err(m) => return unverified(&m),
    };
    let man = read.manifest.clone();
    let state = if man.db != name || man.stamp != stamp {
        if failed {
            State::Failed
        } else {
            State::Unverified("the folder's name is not the manifest's stamp".into())
        }
    } else if let Some(master) = master {
        // The MAC is checked under the key of the backup's own key file - which this master key must open.  A backup
        // made under another master key (an earlier generation) is `needs kit G`: its sums are all that can be checked.
        // (K19 / K21: a backup of an earlier master whose kit this installation still holds is read with the master its own lock gives)
        let Some(own) = super::oldmaster::master_of(&man, master) else {
            return Some(Entry { db: name.to_string(), stamp: stamp.to_string(), folder: folder.to_string(), dir, state: if failed { State::Failed } else { State::NeedsKit(man.kit_number()) }, manifest: man, bytes, abandoned: false });
        };
        match crate::keyfile::read_any(&paths_in(&dir, name), &own) {
            Ok(crate::keyfile::Read::V2(kf)) if kf.db_id == man.db_id => {
                if !read.mac_holds(kf.db_key.key()) {
                    if failed { State::Failed } else { State::Unverified("the manifest's MAC does not hold".into()) }
                } else if failed {
                    State::Failed
                } else {
                    State::Verified
                }
            }
            Ok(_) => State::Unverified("the key file is not this database's".into()),
            Err(_) if failed => State::Failed,
            Err(e) => State::Unverified(format!("the backup's key file cannot be read: {}", e)),
        }
    } else if failed {
        State::Failed
    } else {
        State::Unverified("the master key is not available to check the MAC".into())
    };
    Some(Entry { db: name.to_string(), stamp: stamp.to_string(), folder: folder.to_string(), dir, state, manifest: man, bytes, abandoned: false })
}

/// The line the database stands on now.  For the backups folder of a data directory it is the database's own
/// (`DATA/NAME.line`, written by a swap) when there is one; else the highest line any backup carries.
pub fn current_line(root: &Path, name: &str, entries: &[Entry]) -> super::line::Line {
    if root.file_name().is_some_and(|n| n == super::FOLDER) {
        if let Some(data) = root.parent() {
            if super::line::path_of(&data.join(name)).exists() {
                return super::line::read(&data.join(name));
            }
        }
    }
    entries
        .iter()
        .filter(|e| e.manifest.data_format != 0)
        .max_by_key(|e| e.manifest.line)
        .map(|e| super::line::Line { number: e.manifest.line, parent: e.manifest.parent_line, fork_position: e.manifest.fork_position })
        .unwrap_or_default()
}

/// The lines a restore may use, each with the highest archive position it may take from that line: the current line
/// (no limit), its parent up to the position the current line forked at, and so on up the ancestors.
pub fn ancestry(entries: &[Entry], current: &super::line::Line) -> Vec<(u64, Option<u64>)> {
    let mut out = vec![(current.number, None)];
    let (mut parent, mut limit) = (current.parent, current.fork_position);
    for _ in 0..64 {
        let (Some(p), Some(l)) = (parent, limit) else { break };
        out.push((p, Some(l)));
        match entries.iter().find(|e| e.manifest.data_format != 0 && e.manifest.line == p) {
            Some(e) => {
                parent = e.manifest.parent_line;
                limit = e.manifest.fork_position;
            }
            None => break,
        }
    }
    out
}

/// True when the backup is on a line a restore may use, at a position it may take.
pub fn on_ancestry(e: &Entry, lines: &[(u64, Option<u64>)]) -> bool {
    lines.iter().any(|(l, lim)| *l == e.manifest.line && lim.is_none_or(|x| e.manifest.position <= x))
}

/// The backups of one database, newest first: by line, then archive position (never by name); the folders that
/// have no manifest last, newest name first.
pub fn of_database(root: &Path, name: &str, master: Option<&SecretKey>) -> Vec<Entry> {
    let mut v: Vec<Entry> = match std::fs::read_dir(db_dir(root, name)) {
        Ok(rd) => rd.flatten().filter_map(|e| classify(root, name, &e.file_name().to_string_lossy(), master)).collect(),
        Err(_) => Vec::new(),
    };
    v.sort_by(|a, b| (b.manifest.line, b.manifest.position, &b.stamp).cmp(&(a.manifest.line, a.manifest.position, &a.stamp)));
    let current = current_line(root, name, &v);
    let lines = ancestry(&v, &current);
    for e in v.iter_mut() {
        e.abandoned = e.manifest.data_format != 0 && !on_ancestry(e, &lines);
    }
    v
}

/// The databases that have a folder of backups.
pub fn databases(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = match std::fs::read_dir(root) {
        Ok(rd) => rd.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| names::valid_db_name(n)).collect(),
        Err(_) => Vec::new(),
    };
    v.sort();
    v
}

/// Every backup, database by database (the system database last), newest first within each.
pub fn all(root: &Path, master: Option<&SecretKey>) -> Vec<Entry> {
    let mut dbs = databases(root);
    dbs.sort_by_key(|n| (n == names::SYSTEM, n.clone()));
    dbs.iter().flat_map(|n| of_database(root, n, master)).collect()
}

/// The newest verified backup of a database on its current line (the highest archive position of the highest line).
pub fn newest_verified(root: &Path, name: &str, master: Option<&SecretKey>) -> Option<Entry> {
    of_database(root, name, master).into_iter().find(|e| e.state == State::Verified && !e.abandoned)
}
