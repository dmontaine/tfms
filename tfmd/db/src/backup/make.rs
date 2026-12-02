// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Making a backup (backup design 1): one pin, the copies, the manifest, the verification, the rename.

use super::manifest::{self, FileEntry, Manifest};
use super::names;
use super::{db_dir, lock, paths_in, BackupError, Kind, Pin};
use crate::Database;
use crypto::SecretKey;
use journal::audit;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// What `backup_now` is told.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The system setting `backup_security` is `open`: the backup also holds the database key in clear (`KEY`).
    pub open: bool,
    /// The instant to stamp the backup with (tests); the real clock when None.
    pub now_ms: Option<u64>,
    /// The recovery lock the manifest carries (`recovery-k2-names.md` K11): the caller that holds the system database makes it; None writes
    /// no `recovery` member (the engine alone, a test).
    pub recovery: Option<crate::recovery::Member>,
}

/// A backup that was made and verified.
#[derive(Debug, Clone)]
pub struct Made {
    pub db: String,
    pub stamp: String,
    pub created_ms: u64,
    pub line: u64,
    pub archive_position: u64,
    pub records: u64,
    pub security: String,
    /// The bytes of every file of the folder.
    pub bytes: u64,
    pub segment_frames: u64,
    pub dir: PathBuf,
}

/// Makes the folder `dir` and everything under it writable and removes it (a verified backup is 0500 / 0400).
pub fn remove_tree(dir: &Path) -> std::io::Result<()> {
    fn open_up(p: &Path) {
        let Ok(md) = std::fs::symlink_metadata(p) else { return };
        if md.file_type().is_symlink() {
            return;
        }
        if md.is_dir() {
            let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
            if let Ok(rd) = std::fs::read_dir(p) {
                for e in rd.flatten() {
                    open_up(&e.path());
                }
            }
        }
    }
    open_up(dir);
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub(crate) fn sync_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::File::open(dir).and_then(|d| d.sync_all())
}

pub(crate) fn file_len(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

fn with_suffix(p: &Path, s: &str) -> PathBuf {
    let mut o = p.as_os_str().to_owned();
    o.push(s);
    PathBuf::from(o)
}

/// The number of records of the pinned data file: the rows of every file's keyspace.
pub(crate) fn records_of_pin(pin: &store::BackupPin) -> Result<u64, BackupError> {
    let wanted = catalog::filerec::data_keyspaces(&|ks| pin.range(ks, None, None, store::Direction::Forward, None))?;
    let mut n = 0;
    for k in wanted {
        n += pin.count(k)?;
    }
    Ok(n)
}

/// The number of records of a data file read from a backup folder (what verification compares).
pub(crate) fn records_of_file(file: &store::RawFile) -> Result<u64, store::Error> {
    let wanted = catalog::filerec::data_keyspaces(&|ks| file.range(ks, None, None, store::Direction::Forward, None))?;
    Ok(file.keyspaces()?.into_iter().filter(|c| wanted.contains(&c.ks)).map(|c| c.rows).sum())
}

/// The free space the check sees at `at`: the file system's, lowered by the test hook when it is set.
pub(crate) fn free_bytes(at: &Path) -> Option<u64> {
    let real = oslayer::free_bytes(at);
    let hook = text::wmvenv::var(super::FREE_BYTES_ENV).and_then(|v| v.trim().parse::<u64>().ok());
    match (real, hook) {
        (Some(r), Some(h)) => Some(r.min(h)),
        (r, h) => r.or(h),
    }
}

fn note_failure(ndir: &Path, reason: &str) {
    let tmp = ndir.join(format!("{}.tmp", super::LAST_FAILURE));
    let body = text::json::Json::Obj(vec![("at".into(), text::json::Json::Str(names::iso(audit::now_ms()))), ("reason".into(), text::json::Json::Str(reason.to_string()))]).to_text();
    let _ = std::fs::remove_file(&tmp);
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp) {
        if f.write_all(body.as_bytes()).and_then(|_| f.sync_all()).is_ok() {
            let _ = std::fs::rename(&tmp, ndir.join(super::LAST_FAILURE));
        }
    }
}

/// The newest attempt that failed: when, and why (None when the last attempt made a backup).
pub fn last_failure(root: &Path, name: &str) -> Option<(String, String)> {
    let t = std::fs::read_to_string(db_dir(root, name).join(super::LAST_FAILURE)).ok()?;
    let text::json::Json::Obj(o) = text::json::parse(&t).ok()? else { return None };
    let g = |k: &str| o.iter().find(|(n, _)| n == k).and_then(|(_, v)| if let text::json::Json::Str(s) = v { Some(s.clone()) } else { None });
    Some((g("at")?, g("reason")?))
}

/// Makes one backup of `db` in `root/NAME/` and verifies it before it is given its name.  On any failure nothing
/// is left of it and the reason is kept (`last_failure`).
pub fn backup_now(root: &Path, db: &Database, master: &SecretKey, opts: &Options) -> Result<Made, BackupError> {
    let name = db.name().to_string();
    if !names::valid_db_name(&name) {
        return Err(BackupError::new(Kind::NotFound, format!("{} is not a database name", name)));
    }
    std::fs::create_dir_all(root)?;
    let _ = std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700));
    let _lock = lock(root, &name)?;
    let ndir = db_dir(root, &name);
    std::fs::create_dir_all(&ndir)?;
    let _ = std::fs::set_permissions(&ndir, std::fs::Permissions::from_mode(0o700));
    // A start removes what an earlier attempt left.
    if let Ok(rd) = std::fs::read_dir(&ndir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.ends_with(names::PARTIAL_SUFFIX) {
                let _ = remove_tree(&e.path());
            }
        }
    }
    let r = attempt(root, &ndir, db, master, opts);
    match &r {
        Ok(_) => {
            let _ = std::fs::remove_file(ndir.join(super::LAST_FAILURE));
        }
        Err(e) => note_failure(&ndir, &e.message),
    }
    r
}

fn attempt(root: &Path, ndir: &Path, db: &Database, master: &SecretKey, opts: &Options) -> Result<Made, BackupError> {
    let name = db.name().to_string();
    let live = db.paths();
    // The free-space check: the files to be written, the segment at most the archive, and the fixed margin.
    let needed = file_len(&live.data) + file_len(&with_suffix(&live.data, "-wal")) + file_len(&live.audit) + file_len(&with_suffix(&live.audit, "-wal")) + file_len(&live.key) + file_len(&live.archive) + super::FREE_MARGIN_BYTES;
    if let Some(free) = free_bytes(root) {
        if free < needed {
            return Err(BackupError::new(
                Kind::Space { needed, free },
                format!("there is not enough free space for a backup of {}: it needs {} bytes (its files and a margin of {}) and {} are free where the backups are kept", name, needed, super::FREE_MARGIN_BYTES, free),
            ));
        }
    }
    // The stamp: the creation time to the second.  Two backups in one second wait for the next.
    let mut now = opts.now_ms.unwrap_or_else(audit::now_ms);
    let mut stamp = names::stamp_of(now);
    let taken = |s: &str| ["", names::FAILED_PREFIX].iter().any(|p| ndir.join(format!("{}{}", p, s)).exists()) || ndir.join(format!("{}{}", s, names::PARTIAL_SUFFIX)).exists();
    while taken(&stamp) {
        if opts.now_ms.is_some() {
            return Err(BackupError::failed(format!("a backup of {} stamped {} exists already", name, stamp)));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        now = audit::now_ms();
        stamp = names::stamp_of(now);
    }
    let part = ndir.join(format!("{}{}", stamp, names::PARTIAL_SUFFIX));
    std::fs::create_dir(&part)?;
    std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o700))?;
    let made = (|| -> Result<Made, BackupError> {
        let pin = db.backup_pin()?;
        make_in(root, ndir, &part, &stamp, now, db, master, opts, pin)
    })();
    match made {
        Ok(m) => Ok(m),
        Err(e) => {
            let _ = remove_tree(&part);
            Err(e)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn make_in(root: &Path, ndir: &Path, part: &Path, stamp: &str, created_ms: u64, db: &Database, master: &SecretKey, opts: &Options, pin: Pin) -> Result<Made, BackupError> {
    let name = db.name().to_string();
    let live = db.paths();
    let kf = db.key_file();
    let to = paths_in(part, &name);
    // The data and the audit: SQLite's online backup of the pinned moment, each copy keyed as its original.
    let records = records_of_pin(&pin.data)?;
    // the format the pinned file declares: 3, or 4 once a rekey rebuilt it (an older build refuses 4 rather than read `e3` as plain text)
    let data_format = pin.data.format()?;
    let cipher = pin.data.cipher_settings();
    pin.data.copy_to(&to.data)?;
    pin.audit.file.copy_to(&to.audit)?;
    // The key file as it is (wrapped under the master key, so a backup alone is useless).
    {
        let bytes = std::fs::read(&live.key)?;
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&to.key)?;
        f.write_all(&bytes).and_then(|_| f.sync_all())?;
    }
    // The segment of the archive: from the previous verified backup's position when it is on this archive's chain.
    let arch = &db.journals().archive;
    let pos = pin.archive;
    let prev = super::list::newest_verified(root, &name, Some(master));
    let from = match &prev {
        Some(p) if p.manifest.db_id == db.db_id() && p.manifest.position >= pos.base_seq && p.manifest.position <= pos.seq && arch.hash_of(p.manifest.position).ok().flatten().map(|h| crypto::to_hex(&h)) == Some(p.manifest.chain_hash.clone()) => {
            p.manifest.position
        }
        _ => pos.base_seq,
    };
    let line = super::line::read(&live.base);
    let seg = arch.copy_segment(from, pos.seq, &to.archive)?;
    if crypto::to_hex(&seg.last_hash) != crypto::to_hex(&pos.hash) {
        return Err(BackupError::failed("the segment of the archive does not end at the hash the pin noted: the archive changed while it was copied"));
    }
    let db_key = kf.db_key.key();
    let mut files: Vec<(String, PathBuf)> = vec![
        (format!("{}.wmv", name), to.data.clone()),
        (format!("{}.key", name), to.key.clone()),
        (format!("{}.audit", name), to.audit.clone()),
        (format!("{}.wal-archive", name), to.archive.clone()),
    ];
    if opts.open {
        // (the field root lines are what a restore on another machine needs to read the encrypted fields of the copy)
        // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
        let body = format!(
            "TFMD-OPEN-KEY-1\ndb_id={}\ngeneration={}\ndatabase_key={}\nfield_root_generation={}\nfield_root={}\n",
            db.db_id(),
            kf.db_key_gen(),
            crypto::to_hex(db_key.as_bytes()),
            kf.field_root_gen(),
            crypto::to_hex(kf.field_root.key().as_bytes())
        );
        let p = part.join(super::OPEN_KEY_FILE);
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&p)?;
        f.write_all(body.as_bytes()).and_then(|_| f.sync_all())?;
        files.push((super::OPEN_KEY_FILE.to_string(), p));
    }
    // The files as they are on disk now (fsynced above), hashed as read back.
    let mut entries = Vec::new();
    let mut bytes = 0u64;
    for (n, p) in &files {
        let (sha, size) = super::sha::file_digest(p)?;
        bytes += size;
        entries.push(FileEntry { name: n.clone(), size, sha256: sha });
    }
    // a backup taken while a rekey's values are being sealed again holds two root generations in the copied data file: the top-level member
    // `field_root_generations: [G, G+1]` says so (absent otherwise: s16 item 3); an older reader keeps it and the MAC still covers it
    let mut extra: Vec<(String, text::json::Json)> = Vec::new();
    if let Some(st) = pin.data.get(store::ks::ACTION_CONFIRMATIONS, crate::rekey::STATE_KEY)?.and_then(|v| std::str::from_utf8(&v).ok().and_then(|t| text::json::parse(t).ok())).and_then(|j| crate::rekey::RotState::from_json(&j)) {
        if st.phase == crate::rekey::PHASE_VALUES {
            extra.push(("field_root_generations".into(), text::json::Json::Arr(vec![text::json::Json::Num(st.field_root_from.to_string()), text::json::Json::Num(st.field_root_to.to_string())])));
        }
    }
    let m = Manifest {
        db: name.clone(),
        db_id: db.db_id().to_string(),
        stamp: stamp.to_string(),
        created_ms,
        tfmd_version: env!("CARGO_PKG_VERSION").to_string(),
        data_format,
        // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
        archive_magic: "TFMDWAL3".to_string(),
        cipher,
        position: pos.seq,
        chain_hash: crypto::to_hex(&pos.hash),
        state_position: pin.state_seq,
        segment_base: seg.base_seq,
        segment_base_hash: crypto::to_hex(&seg.base_hash),
        segment_frames: seg.frames,
        line: line.number,
        parent_line: line.parent,
        fork_position: line.fork_position,
        audit_count: pin.audit.entries,
        audit_head: crypto::to_hex(&pin.audit.head),
        records,
        master_id: crate::keyfile::fingerprint_text(&kf.master_fp),
        // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
        db_key_id: manifest::key_id(db_key, "tfmd database key id v1"),
        master_gen: kf.master_gen,
        db_key_gen: kf.db_key_gen(),
        field_root_gen: kf.field_root_gen(),
        kind: "full".into(),
        base: String::new(),
        security: if opts.open { "open" } else { "sealed" }.into(),
        files: entries.clone(),
        erasure_ledger: None,
        recovery: opts.recovery.clone(),
        extra,
    };
    let text = m.encode(db_key);
    let mpath = part.join(super::MANIFEST_FILE);
    {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&mpath)?;
        f.write_all(text.as_bytes()).and_then(|_| f.sync_all())?;
    }
    // SHA256SUMS: what `sha256sum -c` reads, for every file but itself.
    {
        let (msha, _) = super::sha::file_digest(&mpath)?;
        let mut lines: Vec<(String, String)> = entries.iter().map(|e| (e.name.clone(), e.sha256.clone())).collect();
        lines.push((super::MANIFEST_FILE.to_string(), msha));
        lines.sort();
        let body: String = lines.iter().map(|(n, h)| format!("{}  {}\n", h, n)).collect();
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(part.join(super::SUMS_FILE))?;
        f.write_all(body.as_bytes()).and_then(|_| f.sync_all())?;
    }
    sync_dir(part)?;
    // The pin is not needed any more: the write-ahead log can be folded again.
    drop(pin);
    // Verified the way a restore will open it: with its OWN key file, read-only, before it has its name.
    match super::verify::check_dir(part, &name, stamp, master, kf.master_gen) {
        super::verify::Check::Verified(_) => {}
        super::verify::Check::NeedsKit(_) => return Err(BackupError::failed("the backup just made needs a recovery kit of an earlier generation: it was not kept")),
        super::verify::Check::Wrong(why) => return Err(BackupError::failed(format!("the backup of {} did not verify and was not kept: {}", name, why))),
        super::verify::Check::Unchecked(why) => return Err(BackupError::failed(format!("the backup of {} could not be checked and was not kept: {}", name, why))),
    }
    // Read-only from here on: files 0400 in a folder 0500.
    for (_, p) in &files {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o400))?;
    }
    for n in [super::MANIFEST_FILE, super::SUMS_FILE] {
        std::fs::set_permissions(part.join(n), std::fs::Permissions::from_mode(0o400))?;
    }
    std::fs::set_permissions(part, std::fs::Permissions::from_mode(0o500))?;
    sync_dir(part)?;
    let final_dir = ndir.join(stamp);
    std::fs::rename(part, &final_dir)?;
    sync_dir(ndir)?;
    Ok(Made {
        db: name,
        stamp: stamp.to_string(),
        created_ms,
        line: m.line,
        archive_position: m.position,
        records,
        security: m.security.clone(),
        bytes: bytes + file_len(&final_dir.join(super::MANIFEST_FILE)) + file_len(&final_dir.join(super::SUMS_FILE)),
        segment_frames: seg.frames,
        dir: final_dir,
    })
}
