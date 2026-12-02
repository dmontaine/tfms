// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `wmv install --restore DIR`: a whole installation brought back on a new machine from its backups and the typed recovery
//! key (backups stage 5, `cleanroom/shared/backup-stage5-names.md` rows 8, 31, 46, 52, 59, 84 and N16-N18).
//!
//! ALL OR NOTHING.  First everything is read and nothing is written: the newest verified backup on the highest line of every
//! database in the carried folder, its master key id against the key's, and each chosen backup RE-VERIFIED under the typed key
//! (its key file authenticate-unwrapped, the manifest's MAC, the sums, the files - never a stored `verified`).  Then every
//! database is built in `D/.install-restore.partial/`, the new machine's quiet switches are set, the system audit says so, and
//! only then the files are renamed into `D` and the key file is renamed LAST (the folder is synced).  A run that stops
//! anywhere leaves a folder the next run removes with whatever the first made.

use crate::{Config, System};
use crypto::SecretKey;
use db::backup::list::{self, State};
use db::backup::restore::{self, Request, Target};
use db::backup::{names, verify};
use db::recovery::{Secret, Unlocked};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The folder everything is built in, inside the data directory.
pub const STAGING: &str = ".install-restore.partial";
/// What the first run meant to make (file names in the data directory), so a rerun can remove what a killed run left.
const PLAN: &str = "PLAN";

/// One database restored.
#[derive(Debug, Clone)]
pub struct RestoredDb {
    pub db: String,
    pub stamp: String,
    pub line: u64,
    pub archive_position: u64,
    pub records: u64,
}

/// What a restore did.
#[derive(Debug, Clone)]
pub struct Done {
    pub databases: Vec<RestoredDb>,
    /// There was no system backup in the folder: a new system database was made under the adopted key.
    pub system_new: bool,
}

/// What the caller seals or writes.  `File` is the development form (a hex key file, mode 0600); `None` leaves it to the
/// caller's `before_renames` (the installed form seals a credential there).
pub enum KeyTarget<'a> {
    File(&'a Path),
    None,
}

struct Chosen {
    db: String,
    stamp: String,
    /// The folder holds a backup of this same database under NEWER keys (a later database key or master key) than the one chosen: what is
    /// brought back is under keys from before a rotation, perhaps one after a theft (s15 "Restores").
    older_keys: bool,
}

fn io(path: &Path, e: std::io::Error) -> String {
    format!("{}: {}", path.display(), db::master::reason(&e))
}

fn sync_dir(dir: &Path) {
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
}

fn key_hex_line(key: &SecretKey) -> Vec<u8> {
    let mut t = crypto::to_hex(key.as_bytes()).into_bytes();
    t.push(b'\n');
    t
}

/// The typed recovery secret and what it opened (`db::recovery::unlock_backups`): the restore adopts the master key it gives, writes
/// `DATA/recovery.lock` and, when the carried folder has no system backup, records the secret in the new system database.
pub struct Adopted<'a> {
    pub secret: &'a Secret,
    pub unlocked: &'a Unlocked,
}

/// The read-only phase: which backup of which database is restored, every lock opened and every backup proven under the unlocked master
/// key.  Nothing is written.
pub fn survey(backups: &Path, unlocked: &Unlocked) -> Result<Vec<(String, String)>, String> {
    Ok(choose_all(backups, &unlocked.master)?.into_iter().map(|c| (c.db, c.stamp)).collect())
}

fn choose_all(backups: &Path, key: &SecretKey) -> Result<Vec<Chosen>, String> {
    if !backups.is_dir() {
        return Err(format!("{} is not a folder of backups", backups.display()));
    }
    let kit_id = db::keyfile::fingerprint_text(&db::keyfile::fingerprint(key));
    let mut dbs = list::databases(backups);
    dbs.sort_by_key(|n| (n != names::SYSTEM, n.clone()));
    let mut chosen = Vec::new();
    for name in dbs {
        let entries = list::of_database(backups, &name, Some(key));
        // the newest backup that is a backup (a FAILED- one, one with no manifest and the abandoned lines are ignored)
        let Some(newest) = entries.iter().find(|e| matches!(e.state, State::Verified | State::NeedsKit(_)) && !e.abandoned) else { continue };
        if newest.state != State::Verified {
            return Err(format!(
                "the backups of {} in {} were made under the master key {} (its id), which is not the recovery key's (id {}): they cannot be brought back with this recovery key (the folder {})",
                name,
                backups.display(),
                newest.manifest.master_id,
                kit_id.to_ascii_uppercase(),
                backups.join(&name).display()
            ));
        }
        if newest.manifest.data_format != store::FORMAT && newest.manifest.data_format != store::FORMAT_ROTATED {
            return Err(format!("the backup {} of {} is in storage format {}, and this build restores storage formats {} and {} only", newest.stamp, name, newest.manifest.data_format, store::FORMAT, store::FORMAT_ROTATED));
        }
        // the proof: its key file is authenticate-unwrapped under the typed key and every file is checked, now
        match verify::check_dir(&newest.dir, &name, &newest.stamp, key, newest.manifest.master_gen) {
            verify::Check::Verified(_) => {}
            verify::Check::Wrong(why) => return Err(format!("the backup {} of {} does not verify under this recovery key: {}", newest.stamp, name, why)),
            verify::Check::Unchecked(why) => return Err(format!("the backup {} of {} could not be checked: {}", newest.stamp, name, why)),
            verify::Check::NeedsKit(m) => return Err(format!("the backup {} of {} was made under the master key {}, which is not the recovery key's (id {})", newest.stamp, name, m.master_id, kit_id.to_ascii_uppercase())),
        }
        let older_keys = entries.iter().any(|e| e.state != State::Failed && !e.abandoned && e.manifest.db_id == newest.manifest.db_id && (e.manifest.db_key_gen > newest.manifest.db_key_gen || e.manifest.master_gen > newest.manifest.master_gen));
        chosen.push(Chosen { db: name, stamp: newest.stamp.clone(), older_keys });
    }
    Ok(chosen)
}

/// Removes what a killed `install --restore` left: the staging folder and the files its plan names in the data directory.
fn clean_leftovers(data_dir: &Path, key_new: Option<&Path>) {
    let staging = data_dir.join(STAGING);
    if let Ok(plan) = std::fs::read_to_string(staging.join(PLAN)) {
        for line in plan.lines() {
            // only plain file names of the data directory, never a path
            if !line.is_empty() && !line.contains('/') && !line.starts_with('.') {
                let _ = std::fs::remove_file(data_dir.join(line));
            }
        }
    }
    if staging.exists() {
        let _ = db::backup::make::remove_tree(&staging);
    }
    if let Some(k) = key_new {
        let _ = std::fs::remove_file(k);
    }
}

fn holds_a_database(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().any(|e| e.file_name().to_str().is_some_and(|n| n.ends_with(".wmv") || n.ends_with(".tfmd") || n.ends_with(".key"))))
        .unwrap_or(false)
}

fn key_new_of(key_file: &Path) -> PathBuf {
    let mut s = key_file.as_os_str().to_owned();
    s.push(".new");
    PathBuf::from(s)
}

/// Brings the installation back: `backups` is the carried folder (`DIR/NAME/STAMP/`), `data_dir` must hold no database, and with
/// `KeyTarget::File(F)` F must not exist and is written last.  `before_renames` runs after the staging and before the first
/// rename (the installed form seals its credential there); an Err from it undoes everything.
pub fn restore(data_dir: &Path, backups: &Path, kit: &Adopted<'_>, key_target: KeyTarget<'_>, actor: &str, before_renames: Option<&mut dyn FnMut() -> Result<(), String>>) -> Result<Done, String> {
    restore_from(data_dir, backups, kit, key_target, actor, "typed", before_renames)
}

/// As `restore`, saying where the key came from (`typed`, or `sealed_file` for `--kit-file`): the audit entry gains `source`.
pub fn restore_from(data_dir: &Path, backups: &Path, kit: &Adopted<'_>, key_target: KeyTarget<'_>, actor: &str, source: &str, mut before_renames: Option<&mut dyn FnMut() -> Result<(), String>>) -> Result<Done, String> {
    let key = &kit.unlocked.master;
    let key_file = match &key_target {
        KeyTarget::File(f) => Some(f.to_path_buf()),
        KeyTarget::None => None,
    };
    let key_new = key_file.as_deref().map(key_new_of);
    // a killed run's leftovers go first (a rerun restores, it is never refused for them)
    if data_dir.exists() {
        clean_leftovers(data_dir, key_new.as_deref());
    }
    // ---- the read-only phase
    if let Some(f) = &key_file {
        if std::fs::symlink_metadata(f).is_ok() {
            return Err(format!("the key file {} exists already: this machine has a master key, and `install --restore` makes the machine's first one", f.display()));
        }
    }
    if data_dir.exists() && holds_a_database(data_dir) {
        return Err(format!("{} holds a database already: `install --restore` brings an installation back on a machine that has none (nothing was changed)", data_dir.display()));
    }
    let chosen = choose_all(backups, key)?;
    if chosen.is_empty() {
        return Err(format!("{} holds no backup that can be restored (a folder NAME/STAMP/ of verified backups per database)", backups.display()));
    }
    // ---- the staging
    if !data_dir.exists() {
        std::fs::create_dir_all(data_dir).map_err(|e| io(data_dir, e))?;
        let _ = std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700));
    }
    let staging = data_dir.join(STAGING);
    std::fs::create_dir(&staging).map_err(|e| io(&staging, e))?;
    std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o700)).map_err(|e| io(&staging, e))?;
    let mut moved: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<Done, String> {
        let mut out: Vec<RestoredDb> = Vec::new();
        for c in &chosen {
            let req = Request {
                data_dir: &staging,
                root: backups,
                lock_root: &staging,
                name: &c.db,
                target: Target::Latest,
                as_name: Some(&c.db),
                master: key,
                master_gen: kit.unlocked.master_gen,
                live: None,
                now_ms: names::ms_now(),
            };
            let p = restore::prepare_as_is(&req).map_err(|e| format!("{}: {}", c.db, e.message))?;
            out.push(RestoredDb { db: c.db.clone(), stamp: p.backup.clone(), line: p.line, archive_position: p.last_transaction, records: p.records });
        }
        let system_new = !out.iter().any(|d| d.db == names::SYSTEM);
        // the other databases start quiet (stage 3's switches)
        for d in out.iter().filter(|d| d.db != names::SYSTEM) {
            let opened = db::Database::open(&staging.join(&d.db), key).map_err(|e| format!("{}: the restored database does not open: {}", d.db, e))?;
            restore_quiet(&opened).map_err(|e| format!("{}: {}", d.db, e))?;
        }
        // the system database: restored or made new, and the audit entry that says what was done
        {
            let cfg = Config::default();
            let sys = if system_new { System::create(&staging, key, cfg)? } else { System::open(&staging, key, cfg)? };
            let list: Vec<String> = out.iter().map(|d| format!("{} {}", d.db, d.stamp)).collect();
            let note = crate::Note::new(
                "backup.install_restored",
                format!("this installation was brought back on this machine from the backups {}{}; each restored database started quiet and keeps the audit copy of its backup, continued by this entry", list.join(", "), if system_new { " (the folder held no backup of the system database: a new one was made, with no people in it)" } else { "" }),
            )
            .s("kit_id", &kit.unlocked.kit_id)
            .n("kit_no", kit.unlocked.kit_no as u64)
            .s("master_id", &db::recovery::id_of(key))
            .s("source", source)
            .list("databases", &list);
            sys.audit_note(actor, "local", journal::audit::Action::KeyEvent, journal::audit::Outcome::Success, names::SYSTEM, &note)?;
            // no system backup in the folder: the new system database learns the secret from the typed paper and the lock's header (K15)
            if system_new {
                sys.recovery_adopt(kit.secret, &kit.unlocked.k, &kit.unlocked.params, kit.unlocked.kit_no, actor, "local")?;
            }
            // what came back is under keys from before a rotation (the folder holds newer ones that were not used): `wmv key rotate
            // --after-theft` is owed, and the health page says so until it has been done
            if chosen.iter().any(|c| c.older_keys) {
                sys.after_theft_mark_owed()?;
            }
        }
        let mut all: Vec<RestoredDb> = out;
        if system_new {
            all.insert(0, RestoredDb { db: names::SYSTEM.to_string(), stamp: String::new(), line: 0, archive_position: 0, records: 0 });
        }
        // what will be made in the data directory, written down before anything is renamed
        let mut files: Vec<String> = Vec::new();
        for d in &all {
            for ext in ["audit", "wal-archive", "key", "wmv"] {
                files.push(format!("{}.{}", d.db, ext));
            }
        }
        files.push(crate::kit::LOCK_FILE.to_string());
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(staging.join(PLAN)).map_err(|e| io(&staging, e))?;
        f.write_all(files.join("\n").as_bytes()).and_then(|_| f.sync_all()).map_err(|e| io(&staging, e))?;
        sync_dir(&staging);
        // the lock `key restore` reads (K12): the one that opened, written new in the staging folder and renamed in with the databases
        {
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(staging.join(crate::kit::LOCK_FILE)).map_err(|e| io(&staging, e))?;
            f.write_all(&kit.unlocked.lock).and_then(|_| f.sync_all()).map_err(|e| io(&staging, e))?;
        }
        // the key file, written beside its place and renamed last
        if let Some(kn) = &key_new {
            let mut t = key_hex_line(key);
            let r = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(kn).and_then(|mut f| f.write_all(&t).and_then(|_| f.sync_all()));
            crypto::wipe(&mut t);
            r.map_err(|e| format!("the key file {}: {}", kn.display(), db::master::reason(&e)))?;
        }
        if let Some(h) = before_renames.as_mut() {
            h()?;
        }
        for d in &all {
            for ext in ["audit", "wal-archive", "key", "wmv"] {
                let from = staging.join(format!("{}.{}", d.db, ext));
                if !from.exists() {
                    continue;
                }
                let to = data_dir.join(format!("{}.{}", d.db, ext));
                std::fs::rename(&from, &to).map_err(|e| io(&to, e))?;
                moved.push(to);
            }
        }
        {
            let to = data_dir.join(crate::kit::LOCK_FILE);
            std::fs::rename(staging.join(crate::kit::LOCK_FILE), &to).map_err(|e| io(&to, e))?;
            moved.push(to);
        }
        sync_dir(data_dir);
        if let (Some(kn), Some(f)) = (&key_new, &key_file) {
            std::fs::rename(kn, f).map_err(|e| io(f, e))?;
            if let Some(parent) = f.parent().filter(|p| !p.as_os_str().is_empty()) {
                sync_dir(parent);
            } else {
                sync_dir(Path::new("."));
            }
        }
        Ok(Done { databases: all, system_new })
    })();
    match result {
        Ok(done) => {
            let _ = db::backup::make::remove_tree(&staging);
            sync_dir(data_dir);
            Ok(done)
        }
        Err(m) => {
            for p in moved.iter().rev() {
                let _ = std::fs::remove_file(p);
            }
            if let Some(kn) = &key_new {
                let _ = std::fs::remove_file(kn);
            }
            let _ = db::backup::make::remove_tree(&staging);
            sync_dir(data_dir);
            Err(m)
        }
    }
}

fn restore_quiet(d: &db::Database) -> Result<(), String> {
    db::backup::swap::apply_quiet(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = PathBuf::from(format!("/tmp/wmv-ir-{}-{}", std::process::id(), tag));
        let _ = db::backup::make::remove_tree(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// An installation with a database `main` holding a record, backed up (`--all`), and what to carry.
    fn installation(tag: &str) -> (PathBuf, SecretKey, PathBuf, Secret) {
        let base = tmp(tag);
        let data = base.join("old");
        let key = SecretKey::generate();
        let sys = System::create(&data, &key, Config { moderate_hash: false, ..Config::default() }).unwrap();
        sys.add_user("ann", "Ann", "ann-sign-in-pw-1", true, true, "test").unwrap();
        db::Database::create(&data.join("main"), &key).unwrap();
        for n in sys.backup_all_names() {
            sys.backup_one(&n, "test", "local").unwrap();
        }
        let carried = base.join("carry");
        copy_tree(&data.join("backups"), &carried);
        let secret = sys.recovery_test_secret();
        drop(sys);
        (base, key, carried, secret)
    }

    /// What `wmv install --restore` does first: the typed secret opens the locks of the carried backups.
    fn unlock(carried: &Path, secret: &Secret) -> Result<Unlocked, String> {
        db::recovery::unlock_backups(carried, secret)
    }

    fn go(data: &Path, carried: &Path, secret: &Secret, target: KeyTarget<'_>, stop: Option<&mut dyn FnMut() -> Result<(), String>>) -> Result<Done, String> {
        let un = unlock(carried, secret)?;
        restore(data, carried, &Adopted { secret, unlocked: &un }, target, "test", stop)
    }

    fn copy_tree(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            let (f, t) = (e.path(), to.join(e.file_name()));
            if f.is_dir() {
                copy_tree(&f, &t);
            } else {
                std::fs::copy(&f, &t).unwrap();
            }
        }
    }

    #[test]
    fn a_whole_installation_comes_back_and_the_key_file_is_written_last() {
        let (base, key, carried, secret) = installation("whole");
        let (data, kf) = (base.join("new/data"), base.join("new/master.hex"));
        std::fs::create_dir_all(base.join("new")).unwrap();
        let done = go(&data, &carried, &secret, KeyTarget::File(&kf), None).unwrap();
        assert_eq!(done.databases[0].db, "system", "the system database first");
        assert!(done.databases.iter().any(|d| d.db == "main"));
        assert!(!done.system_new);
        assert_eq!(std::fs::metadata(&kf).unwrap().permissions().mode() & 0o777, 0o600);
        // the lock `key restore` reads is there, 0600, and opens to the master key under the same secret
        let lock = std::fs::read(data.join(crate::kit::LOCK_FILE)).unwrap();
        assert_eq!(std::fs::metadata(data.join(crate::kit::LOCK_FILE)).unwrap().permissions().mode() & 0o777, 0o600);
        let un = unlock(&carried, &secret).unwrap();
        assert_eq!(db::recovery::open_lock(&lock, &un.k).unwrap().as_bytes(), key.as_bytes());
        assert_eq!(std::fs::read_to_string(&kf).unwrap(), format!("{}\n", crypto::to_hex(key.as_bytes())));
        for n in ["system", "main"] {
            assert!(data.join(format!("{}.wmv", n)).exists() && data.join(format!("{}.key", n)).exists());
        }
        assert!(!data.join(STAGING).exists(), "the staging folder is gone");
        // the system database is the restored one (the person is back), and `main` starts quiet
        let sys = System::open(&data, &key, Config { moderate_hash: false, ..Config::default() }).unwrap();
        assert!(sys.user("ann").unwrap().is_some(), "the people are back");
        assert!(sys.jobs_paused("main"));
        // a second run is refused, and changes nothing
        let again = go(&data, &carried, &secret, KeyTarget::File(&base.join("new/other.hex")), None).unwrap_err();
        assert!(again.contains("holds a database"), "{}", again);
        drop(sys);
        let _ = db::backup::make::remove_tree(&base);
    }

    #[test]
    fn another_secret_opens_no_lock_and_writes_nothing_and_a_flipped_lock_byte_refuses_the_whole_restore() {
        let (base, _key, carried, secret) = installation("wrongkey");
        let other = Secret::generate();
        let (data, kf) = (base.join("new/data"), base.join("new/master.hex"));
        std::fs::create_dir_all(&data).unwrap();
        let e = go(&data, &carried, &other, KeyTarget::File(&kf), None).unwrap_err();
        let kit_id = unlock(&carried, &secret).unwrap().kit_id;
        assert!(e.contains("does not open") && e.contains(&kit_id), "{}", e);
        assert!(!kf.exists() && std::fs::read_dir(&data).unwrap().next().is_none(), "nothing at all was written");
        // a backup whose manifest lock was changed: the manifest's MAC no longer holds, and the lock itself does not open
        let main_dir = std::fs::read_dir(carried.join("main")).unwrap().flatten().next().unwrap().path();
        let mpath = main_dir.join("MANIFEST");
        let mut perm = std::fs::metadata(&main_dir).unwrap().permissions();
        perm.set_mode(0o700);
        std::fs::set_permissions(&main_dir, perm).unwrap();
        let mut text = std::fs::read(&mpath).unwrap();
        std::fs::set_permissions(&mpath, std::fs::Permissions::from_mode(0o600)).unwrap();
        let at = text.windows(8).position(|w| w == b"\"lock\":\"").unwrap() + 12;
        text[at] = if text[at] == b'A' { b'B' } else { b'A' };
        std::fs::write(&mpath, &text).unwrap();
        let e = go(&data, &carried, &secret, KeyTarget::File(&kf), None).unwrap_err();
        assert!(e.contains("main") && !kf.exists() && std::fs::read_dir(&data).unwrap().next().is_none(), "{}", e);
        let _ = db::backup::make::remove_tree(&base);
    }

    #[test]
    fn a_backup_with_no_recovery_member_is_refused_by_name_and_nothing_is_written() {
        let (base, _key, carried, secret) = installation("nomember");
        let main_dir = std::fs::read_dir(carried.join("main")).unwrap().flatten().next().unwrap().path();
        std::fs::set_permissions(&main_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mpath = main_dir.join("MANIFEST");
        std::fs::set_permissions(&mpath, std::fs::Permissions::from_mode(0o600)).unwrap();
        let text = String::from_utf8(std::fs::read(&mpath).unwrap()).unwrap();
        let at = text.find(",\"recovery\":").unwrap();
        let end = text[at..].find('}').unwrap() + at + 1;
        std::fs::write(&mpath, format!("{}{}", &text[..at], &text[end..])).unwrap();
        let (data, kf) = (base.join("new/data"), base.join("new/master.hex"));
        std::fs::create_dir_all(&data).unwrap();
        let e = go(&data, &carried, &secret, KeyTarget::File(&kf), None).unwrap_err();
        assert!(e.contains("main") && e.contains("no recovery lock"), "{}", e);
        assert!(!kf.exists() && std::fs::read_dir(&data).unwrap().next().is_none());
        let _ = db::backup::make::remove_tree(&base);
    }

    #[test]
    fn a_failure_after_the_first_write_leaves_no_key_file_and_no_database() {
        let (base, _key, carried, secret) = installation("failafter");
        let (data, kf) = (base.join("new/data"), base.join("new/master.hex"));
        std::fs::create_dir_all(&data).unwrap();
        let mut stop = || -> Result<(), String> { Err("stopped here".to_string()) };
        let e = go(&data, &carried, &secret, KeyTarget::File(&kf), Some(&mut stop)).unwrap_err();
        assert_eq!(e, "stopped here");
        assert!(!kf.exists() && !key_new_of(&kf).exists());
        assert!(std::fs::read_dir(&data).unwrap().next().is_none(), "{:?}", std::fs::read_dir(&data).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
        let _ = db::backup::make::remove_tree(&base);
    }

    #[test]
    fn a_killed_run_leaves_a_folder_the_next_run_removes() {
        let (base, _key, carried, secret) = installation("killed");
        let (data, kf) = (base.join("new/data"), base.join("new/master.hex"));
        std::fs::create_dir_all(&data).unwrap();
        // what a kill between the first rename and the key file leaves: some files in the data directory, the plan, no key file
        let staging = data.join(STAGING);
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join(PLAN), "system.audit\nsystem.wmv\nmain.wmv\n").unwrap();
        std::fs::write(data.join("system.audit"), b"half").unwrap();
        std::fs::write(data.join("system.wmv"), b"half").unwrap();
        let done = go(&data, &carried, &secret, KeyTarget::File(&kf), None).unwrap();
        assert!(done.databases.len() >= 2 && kf.exists());
        let _ = db::backup::make::remove_tree(&base);
    }

    #[test]
    fn no_system_backup_makes_a_new_system_database_and_says_so() {
        let (base, key, carried, secret) = installation("nosystem");
        db::backup::make::remove_tree(&carried.join("system")).unwrap();
        let (data, kf) = (base.join("new/data"), base.join("new/master.hex"));
        std::fs::create_dir_all(&data).unwrap();
        let done = go(&data, &carried, &secret, KeyTarget::File(&kf), None).unwrap();
        assert!(done.system_new);
        assert_eq!(done.databases[0].db, "system");
        assert!(data.join("system.wmv").exists() && data.join("main.wmv").exists());
        // the new system database holds the record rebuilt from the typed paper and the lock's header: it can print the kit and make locks
        let sys = System::open(&data, &key, Config { moderate_hash: false, ..Config::default() }).unwrap();
        let un = unlock(&carried, &secret).unwrap();
        assert_eq!(sys.kit_current_id(), Some(un.kit_id.clone()));
        assert_eq!(sys.recovery_test_secret().data(), secret.data());
        assert_eq!(sys.recovery_current().unwrap().params, un.params);
        let _ = db::backup::make::remove_tree(&base);
    }
}
