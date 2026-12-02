// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The move, on COPIES of the format-1 fixture (`cleanroom/fixtures/format1`, made by the old
//! build and never regenerated; it is only read, to be copied into a scratch directory).  These
//! tests are inside the crate because they read both files with the database key, which the
//! crate does not hand out.  The crash tests, which need the debug-only crash knob and a process
//! to kill, are in `cli/tests/migrate.rs`.

use super::*;
use crate::{master, Database};
use store::Reader;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../cleanroom/fixtures/format1")
}

/// A scratch copy of the fixture's `data/` and master key, removed on drop.
struct Copy {
    root: PathBuf,
}

impl Copy {
    fn new() -> Option<Copy> {
        Copy::made(true)
    }

    /// `rename`: the data files take the current name (`NAME.wmv`); false keeps the fixture's own (`NAME.tfmd`).
    fn made(rename: bool) -> Option<Copy> {
        let src = fixture_dir();
        if !src.join("data").is_dir() {
            eprintln!("the format-1 fixture is not at {}: the move tests are skipped", src.display());
            return None;
        }
        let root = std::env::temp_dir().join(format!("wmv-mig-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(root.join("data")).unwrap();
        for e in std::fs::read_dir(src.join("data")).unwrap() {
            let e = e.unwrap();
            // The fixture was made under the project's first name (`NAME.tfmd`, never regenerated): the copy takes the data file's
            // current name (a database opened under the old name is renamed once, and `an_old_named_copy_...` proves that one).
            let file = e.file_name().to_string_lossy().into_owned();
            let to = match file.strip_suffix(".tfmd") {
                Some(stem) if rename => format!("{}.wmv", stem),
                _ => file,
            };
            std::fs::copy(e.path(), root.join("data").join(to)).unwrap();
        }
        std::fs::copy(src.join("master.hex"), root.join("master.hex")).unwrap();
        std::fs::set_permissions(root.join("master.hex"), std::fs::Permissions::from_mode(0o600)).unwrap();
        Some(Copy { root })
    }

    fn base(&self, name: &str) -> PathBuf {
        self.root.join("data").join(name)
    }

    fn master(&self) -> SecretKey {
        master::load(&self.root.join("master.hex")).unwrap()
    }

    fn key(&self, name: &str) -> SecretKey {
        read_key_file(&Paths::of(&self.base(name)), &self.master()).unwrap()
    }

    /// The four files' bytes, by name.
    fn four(&self, name: &str) -> Vec<Vec<u8>> {
        let p = Paths::of(&self.base(name));
        p.all().iter().map(|f| std::fs::read(f).unwrap()).collect()
    }

    /// Every name in the data directory, the SQLite sidecars (`-shm`, `-wal`) and lock files included.
    fn listing(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.root.join("data")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn all_rows(path: &Path, key: &SecretKey) -> Vec<RawRow> {
    let f = RawFile::open(path, key, Access::ReadOnly).unwrap();
    let mut out = Vec::new();
    for kc in f.keyspaces().unwrap() {
        for_each_row(&f, kc.ks, &mut |r| {
            out.push(r.clone());
            Ok(())
        })
        .unwrap();
    }
    out
}

fn format_of(path: &Path, key: &SecretKey) -> u32 {
    RawFile::open(path, key, Access::ReadOnly).unwrap().format().unwrap()
}

/// The dry run as `wmv db migrate --dry-run` makes it: with the master key's root, which opens the encrypted
/// values (the fixture's master key; the options may hold another root).
fn plan(paths: &Paths, name: &str, key: &SecretKey, opts: &Options) -> Result<Plan> {
    let mut o = opts.clone();
    if o.field_root.is_none() {
        o.field_root = Some(crate::field_root(&master::load(&fixture_dir().join("master.hex")).unwrap()));
    }
    super::plan(paths, name, key, &o)
}

#[test]
fn the_free_space_arithmetic_names_every_part() {
    let n = SpaceNeed::of(100 << 20, 50 << 20, 10 << 20, 1024);
    assert_eq!(n.new_files, (150 << 20) + 4096);
    assert_eq!(n.backup, (160 << 20) + 1024);
    assert_eq!(n.headroom, 16 << 20, "ten percent is 15 MiB: the floor of 16 MiB applies");
    assert_eq!(n.total(), n.new_files + n.backup + n.headroom);
    assert!(n.check(n.total(), Path::new("/d")).is_ok());
    let e = n.check(n.total() - 1, Path::new("/d")).unwrap_err();
    assert!(e.contains(&n.total().to_string()) && e.contains(&n.backup.to_string()) && e.contains(&(n.total() - 1).to_string()), "{}", e);
    // Past 160 MiB of files the margin is a tenth of them.
    assert_eq!(SpaceNeed::of(1 << 30, 0, 0, 0).headroom, (1u64 << 30) / 10);
}

#[test]
fn the_step_names_are_unique_and_in_order() {
    let names: Vec<&str> = STEPS.iter().map(|(n, _)| *n).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), names.len());
    let at = |n: &str| names.iter().position(|x| *x == n).unwrap();
    assert!(at("verify") < at("backup-copy") && at("backup-publish") < at("commit") && at("commit") < at("finish-archive"));
    assert!(at("build-audit") < at("backup-copy"), "everything new is whole before the backup is published");
}

#[test]
fn the_dry_run_changes_no_file_and_finds_the_refusals_of_main() {
    let Some(c) = Copy::new() else { return };
    for name in ["main", "blocker", "system"] {
        let (before, listing) = (c.four(name), c.listing());
        let plan = plan(&Paths::of(&c.base(name)), name, &c.key(name), &Options::default()).unwrap();
        assert_eq!(plan.format, 1);
        assert_eq!(c.four(name), before, "{}: the dry run wrote to a file", name);
        assert_eq!(c.listing(), listing, "{}: the dry run made or removed a file", name);
        let text = plan.render();
        assert!(text.contains("steps:") && text.contains("total:"), "{}", text);
        match name {
            "system" => assert!(plan.can_move() && plan.refusals.is_empty(), "{:?}", plan.refusals),
            "main" => {
                // O2 of ORDERS holds the time 07:05:00.123: three fraction digits.
                assert_eq!(plan.refusals.len(), 1, "{:?}", plan.refusals);
                assert!(plan.refusals[0].starts_with("ORDERS.OTIME: 1 record(s)") && plan.refusals[0].contains("O2"), "{:?}", plan.refusals);
                assert!(text.contains("REFUSED"));
            }
            _ => {
                assert_eq!(plan.refusals.len(), 2, "{:?}", plan.refusals);
                assert!(plan.refusals.iter().any(|r| r.contains("multi2 field outside any group")), "{:?}", plan.refusals);
                assert!(plan.refusals.iter().any(|r| r.contains("fraction digits") && r.contains("W1")), "{:?}", plan.refusals);
            }
        }
        // Every keyspace of the file is counted, and the counts add up.
        let counted: u64 = plan.keyspaces.iter().map(|(k, _)| k.rows).sum();
        assert_eq!(counted, all_rows(&Paths::of(&c.base(name)).data, &c.key(name)).len() as u64);
        assert_eq!(plan.applied, plan.archive.as_ref().unwrap().last_seq, "the data file stands at the archive's last frame");
    }
}

#[test]
fn a_copy_of_the_fixture_under_the_old_file_name_is_renamed_once_by_the_move_and_a_dry_run_leaves_it() {
    let Some(c) = Copy::made(false) else { return };
    let paths = Paths::of(&c.base("main"));
    assert!(exists(&paths.old_data()) && !exists(&paths.data), "the fixture's own name is NAME.tfmd");
    let planned = migrate_database(&paths.base, &c.master(), true, &Options::default()).unwrap();
    assert!(matches!(planned, Outcome::Planned(_)));
    assert!(exists(&paths.old_data()) && !exists(&paths.data), "a dry run changes nothing, the rename included");
    let opts = Options { ignore_refusals: true, ..Options::default() };
    assert!(matches!(migrate_database(&paths.base, &c.master(), false, &opts).unwrap(), Outcome::Moved(_)));
    assert!(exists(&paths.data) && !exists(&paths.old_data()), "NAME.tfmd became NAME.wmv");
    assert!(exists(&c.base("main.format1").join("main.wmv")), "the kept old files carry the new name too");
}

#[test]
fn the_fixtures_main_moves_and_every_record_reads_the_same() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    let rows_before = all_rows(&paths.data, &key);
    let original = c.four("main");
    let plan_before = plan(&paths, "main", &key, &Options::default()).unwrap();
    let audit_before = plan_before.audit_entries;
    let head = plan_before.archive.clone().unwrap();

    // The refusals of main (a three-digit time) stop the move ...
    let refused = migrate_database(&paths.base, &c.master(), false, &Options::default());
    assert!(matches!(refused, Err(Error::Refused { .. })), "{:?}", refused.map(|_| ()));
    assert_eq!(c.four("main"), original, "a refused move changes nothing");
    assert!(!exists(&Names::of(&paths).backup) && !exists(&Names::of(&paths).data_new));

    // ... and, because the refusal is about a time that the stored forms of a later stage would
    // cut (this stage stores the text as it was), a test may go past it.
    let opts = Options { ignore_refusals: true, ..Options::default() };
    let moved = match migrate_database(&paths.base, &c.master(), false, &opts).unwrap() {
        Outcome::Moved(r) => r,
        other => panic!("{:?}", other),
    };
    assert_eq!((moved.rows, moved.archive_frames, moved.resumed), (rows_before.len() as u64, head.last_seq, false));
    assert_eq!(moved.quarantined, plan_before.quarantined);
    // The report says what the dry run said: the alias of CUSTOMERS, with where it is named.
    let said = moved.render();
    assert!(said.contains("alias COMPANY of NAME") && said.contains("aliases dropped (1)"), "{}", said);

    // Format 2: every row of the old file went where the layout says (read again from the old
    // file, not from the build), and the new file holds nothing else.
    assert_eq!(format_of(&paths.data, &key), FORMAT);
    let old_file = RawFile::open(&c.base("main.format1").join("main.wmv"), &key, Access::ReadOnly).unwrap();
    // (the keys the move had: the master key's root, the database's name, and its key as the seed of the ids)
    // and the switches the system database held for main (it had not moved: its own old rows)
    let held = crate::migrate::held_for(&paths.base, "main", &c.master()).unwrap();
    assert_eq!(held.len(), 3, "main's three old switches: {:?}", held);
    let keys = MoveKeys::new(Some(crate::field_root(&c.master())), vec!["main".to_string()]).with_seed(key.clone()).with_held(held);
    let mut layout = Layout::read_with(&old_file, false, &keys).unwrap();
    layout.audit_entries = audit_before;
    let new_rows = all_rows(&paths.data, &key);
    let mut expected: Vec<RawRow> = layout.synthetic();
    for r in &rows_before {
        match layout.route(r.clone()) {
            Routed::Put(x) | Routed::Quarantine(x) => expected.push(x),
            Routed::Many(rows) => expected.extend(rows),
            Routed::Consumed => {}
            Routed::Refused(why) => panic!("{}", why),
        }
    }
    let mut sorted_expected = expected.clone();
    sorted_expected.sort_by(|a, b| (a.ks, &a.key).cmp(&(b.ks, &b.key)));
    assert_eq!(new_rows, sorted_expected);
    // The fixed keyspaces are the new ones: nothing of the old numbering is left under 32 but
    // what the table says, and the files start at 32.
    for r in &new_rows {
        assert!(r.ks >= ks::FIRST_USER || ks::info_of(r.ks).is_some(), "keyspace {}", r.ks);
    }
    let files: Vec<(String, u32, u32)> = layout.files.iter().map(|f| (f.name.clone(), f.old_ks, f.new_ks)).collect();
    assert_eq!(files, vec![("CUSTOMERS".to_string(), 16, 40), ("NOTES".to_string(), 18, 42), ("ORDERS".to_string(), 17, 41)]);
    // file/1 for each, read back through the catalog's own reader.
    for f in &layout.files {
        let rec = new_rows.iter().find(|r| r.ks == ks::FILES && r.key == f.name.as_bytes()).expect("a file record");
        let (row, def) = catalog::filerec::decode(f.name.as_bytes(), &rec.value).expect("file/1");
        assert_eq!((row.ks, row.id.as_str()), (f.new_ks, f.row.id.as_str()));
        assert!(crate::keys::is_id(&row.id), "{:?}", row.id);
        assert_eq!(def.is_some(), f.def.is_some());
    }
    // The dropped alias is kept whole, with what names it.
    let q: Vec<&RawRow> = new_rows.iter().filter(|r| r.ks == ks::QUARANTINE && String::from_utf8_lossy(&r.value).contains("\"kind\":\"alias\"")).collect();
    assert_eq!(q.len(), 1);
    let text = String::from_utf8_lossy(&q[0].value).into_owned();
    assert!(text.contains("\"file\":\"CUSTOMERS\"") && text.contains("\"alias\":\"COMPANY\"") && text.contains("\"field\":\"NAME\""), "{}", text);
    // The records of every file are the same bytes under the new number, and the indexes follow.
    for f in &layout.files {
        let old: Vec<&RawRow> = rows_before.iter().filter(|r| r.ks == f.old_ks).collect();
        let new: Vec<&RawRow> = new_rows.iter().filter(|r| r.ks == f.new_ks).collect();
        assert_eq!(old.len(), new.len(), "{}", f.name);
        for (a, b) in old.iter().zip(&new) {
            if f.rewrites_values() {
                // dates, times and datetimes are digits now: exactly what the rewrite makes of the old record
                let want = f.move_record(&a.key, &a.value, &layout.keys, None).unwrap().remove(0);
                assert_eq!((&want.key, &want.value), (&b.key, &b.value), "{}", f.name);
            } else {
                assert_eq!((&a.key, &a.value), (&b.key, &b.value), "{}", f.name);
            }
        }
        if let Some(d) = &f.def {
            for fid in d.indexes.keys() {
                let o = rows_before.iter().filter(|r| r.ks == legacy::v1_index_ks(f.old_ks, *fid)).count();
                let n = new_rows.iter().filter(|r| r.ks == catalog::index_ks(f.new_ks, *fid)).count();
                if f.rebuild.contains(fid) {
                    // the index on ODATE was still building (it held what it had so far): it is made again,
                    // an entry for every record that holds a value (O5's is in the invalid section)
                    if (f.name.as_str(), *fid) == ("ORDERS", 1) {
                        // the ref by id: its values are written in NFC, so it is made again; one entry for each record, as before
                        assert_eq!(o, n, "the ref index made again");
                    } else {
                        assert_eq!((f.name.as_str(), *fid, n), ("ORDERS", 2, 4), "an index made again");
                    }
                } else {
                    assert_eq!(o, n, "{} index of field {}", f.name, fid);
                }
            }
        }
    }
    // The encrypted values open, in format 2, under the NFC id of their record, to what the format-1 values held
    // (opened here with the format-1 key and the id as it was stored: the NFD one for "Café").
    let root = crate::field_root(&c.master());
    let cust = layout.files.iter().find(|f| f.name == "CUSTOMERS").unwrap();
    let mut opened = 0;
    for r in new_rows.iter().filter(|r| r.ks == cust.new_ks) {
        let stored = catalog::rec::field_slice(&r.value, 3);
        if stored.is_empty() {
            continue;
        }
        assert!(record::enc::is_v2(stored), "{:?} is not stored as e2:", String::from_utf8_lossy(&r.key));
        let id = String::from_utf8_lossy(&r.key).into_owned();
        assert_eq!(id, text::normalize::nfc(&id), "ids are NFC");
        let was = rows_before.iter().find(|o| o.ks == cust.old_ks && text::normalize::nfc(&String::from_utf8_lossy(&o.key)) == id).expect("the old record");
        let plain_before = [was.key.clone(), text::normalize::nfd(&id).into_bytes()]
            .iter()
            .find_map(|spelling| record::enc::open_field(&crate::field_key_v1(&root, "main", cust.old_ks, 3), spelling, 3, catalog::rec::field_slice(&was.value, 3)).ok())
            .expect("the format-1 value opens (under the id as stored, or its NFD spelling)");
        let plain_after = record::enc::open_v2(&keys.v2_key(&cust.row.id, cust.row.key_fid(3)).unwrap(), record::enc::Bound { file_id: &cust.row.id, fid: cust.row.key_fid(3) }, &r.key, stored).expect("the format-2 value opens under the NFC id");
        assert_eq!(plain_before, plain_after, "CUSTOMERS {}", id);
        // not under another record's id
        assert!(record::enc::open_v2(&keys.v2_key(&cust.row.id, cust.row.key_fid(3)).unwrap(), record::enc::Bound { file_id: &cust.row.id, fid: cust.row.key_fid(3) }, b"other", stored).is_err());
        opened += 1;
    }
    assert!(opened >= 3, "C1, C2 and the NFD record");
    assert!(new_rows.iter().any(|r| r.ks == cust.new_ks && r.key == "Caf\u{e9}".as_bytes()), "the NFD id is stored in NFC");
    assert!(!new_rows.iter().any(|r| r.ks == cust.new_ks && r.key == "Cafe\u{301}".as_bytes()));

    // The backup: four files, original names, the originals' content.
    let backup = c.base("main.format1");
    let mut names: Vec<String> = std::fs::read_dir(&backup).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, vec!["main.audit", "main.key", "main.wal-archive", "main.wmv"]);
    assert_eq!(std::fs::read(backup.join("main.key")).unwrap(), original[1]);
    assert_eq!(std::fs::read(backup.join("main.wal-archive")).unwrap(), original[3]);
    assert_eq!(format_of(&backup.join("main.wmv"), &key), 1, "the backup is still format 1");
    assert_eq!(all_rows(&backup.join("main.wmv"), &key), rows_before);
    assert_eq!(format_of(&backup.join("main.audit"), &audit::file_key(&key)), 1);
    assert_eq!(std::fs::metadata(&backup).unwrap().permissions().mode() & 0o777, 0o700);
    // Nothing of the move is left beside the database.
    assert_eq!(c.listing().iter().filter(|n| n.contains(".new") || n.contains(".partial")).count(), 0, "{:?}", c.listing());

    // The new archive continues the old one: its base is the old head.
    let raw = std::fs::read(&paths.archive).unwrap();
    assert_eq!(&raw[..8], b"TFMDWAL3");
    assert_eq!(head.live_seq, head.last_seq, "the fixture's archive ends in an applied commit");
    assert_eq!(u64::from_be_bytes(raw[8..16].try_into().unwrap()), head.last_seq);
    assert_eq!(raw[16..48], head.head);
    assert_eq!(raw.len(), 84, "no frame yet: the move itself is the audit entry; the header names the database's id and the key generation");
    // The key file is version 2 now: the database's id (the same in the data file, the key file and the archive's
    // header), the database key as it was, and the field root stored as generation 1 = what it was derived as.
    let kf = keyfile::read_v2(&paths, &c.master()).unwrap();
    let data_id = RawFile::open(&paths.data, &key, Access::ReadOnly).unwrap().get(ks::DB_ID, b"db_id").unwrap().unwrap();
    assert_eq!(kf.db_id.as_bytes(), data_id.as_slice());
    assert_eq!(&raw[48..80], kf.db_id.as_bytes());
    assert_eq!(u32::from_be_bytes(raw[80..84].try_into().unwrap()), kf.db_key_gen());
    assert_eq!((kf.master_gen, kf.db_key_gen(), kf.field_root_gen()), (1, 1, 1));
    assert_eq!(kf.db_key.key().as_bytes(), key.as_bytes());
    assert_eq!(kf.field_root.key().as_bytes(), crate::field_root(&c.master()).as_bytes(), "generation 1 of the field root is today's derived root");
    assert!(kf.system.is_none(), "only the system database's key file holds the system keys");
    assert_eq!(std::fs::read(keyfile::prev_path(&paths)).unwrap(), original[1], "the previous key file is kept until the next successful open");
    // The new file was made when the old one was.
    assert_eq!(RawFile::open(&paths.data, &key, Access::ReadOnly).unwrap().meta("created").unwrap(), RawFile::open(&backup.join("main.wmv"), &key, Access::ReadOnly).unwrap().meta("created").unwrap());

    // The database opens, reads as before and its audit journal verifies, with two entries more:
    // the move, and the anchor of the new archive's base.
    let db = Database::open(&paths.base, &c.master()).unwrap();
    let v = db.verify_audit().unwrap();
    assert_eq!(v.entries, audit_before + 2);
    let last = db.journals().audit.entries(audit_before, 10).unwrap();
    assert_eq!(last.len(), 2);
    let e = &last[0].1;
    assert_eq!((e.action, e.record_id.as_slice()), (Action::KeyEvent, b"database moved to storage format 3".as_slice()));
    let before_text = String::from_utf8(e.before.clone().unwrap()).unwrap();
    assert!(before_text.contains(&crypto::to_hex(&head.head)) && before_text.contains(&format!("archive frames {}", head.last_seq)), "{}", before_text);
    assert_eq!(last[1].1.action, Action::Anchor);
    assert_eq!(db.journals().audit.last_anchor().unwrap(), Some((head.last_seq, head.head)));
    // `wmv dump`'s output, line for line, as the old build printed it.
    let dump = |range: Vec<(Vec<u8>, Vec<u8>)>| -> Vec<u8> { range.iter().flat_map(|(id, data)| record::encode_line(id, data)).collect() };
    let fx = fixture_dir();
    // The catalog the opened database holds is the one the format-1 catalog said (the fixture's
    // `catalog show`, fact by fact), but for what S2 changed: the keyspace numbers, no aliases.
    let st = db.catalog().state();
    let shown = std::fs::read_to_string(fx.join("catalog-main.json")).unwrap();
    let shown = text::json::parse(&shown).unwrap();
    use catalog::jx::Get;
    let text::json::Json::Arr(old_files) = shown.get("files").unwrap() else { panic!("files") };
    assert_eq!(old_files.len(), st.files.len());
    for of in old_files {
        let name = of.str("name").unwrap();
        let m = &st.files[name];
        assert_eq!(m.row.ks, of.num("keyspace").unwrap() as u32 + 24, "{}", name);
        assert!(crate::keys::is_id(&m.row.id), "{}", name);
        assert_eq!(m.row.sensitive, of.boolean("sensitive").unwrap(), "{}", name);
        assert_eq!(m.def.as_ref().unwrap().description, of.str("description").unwrap(), "{}", name);
        let text::json::Json::Arr(fields) = of.get("fields").unwrap() else { panic!("fields") };
        let d = m.def.as_ref().unwrap();
        assert_eq!(d.fields.len(), fields.len(), "{}", name);
        for f in fields {
            let got = d.field(f.str("name").unwrap()).unwrap();
            assert_eq!((got.id as u64, got.pos as u64), (f.num("id").unwrap(), f.num("position").unwrap()), "{}.{}", name, got.name);
            assert_eq!(got.ty.name(), f.str("type").unwrap());
            assert_eq!(got.shape.name(), f.str("shape").unwrap());
            assert_eq!((got.required, got.unique, got.ci, got.checked), (f.boolean("required").unwrap(), f.boolean("unique").unwrap(), f.boolean("case_insensitive").unwrap(), f.boolean("checked").unwrap()));
            assert_eq!(m.is_encrypted(got.pos), f.boolean("encrypted").unwrap(), "{}.{}", name, got.name);
            assert_eq!(d.indexes.get(&got.id).map(|s| s.name()), f.str("index"), "{}.{}", name, got.name);
            assert_eq!(got.group.as_deref(), f.str("group"), "{}.{}", name, got.name);
        }
    }
    // `wmv dump` of each file's records, line for line, as the old build printed them.
    // CUSTOMERS and NOTES hold encrypted fields: their records read the same once those are opened (an id
    // that was in NFD is in NFC now, and every value is sealed again), so each dump is compared with its
    // encrypted fields in the clear, against what the format-1 values held when they were opened.
    for file in ["CUSTOMERS", "NOTES"] {
        let m = &st.files[file];
        let recs = db.store().range(m.row.ks, None, None, store::Direction::Forward, None).unwrap();
        let clear: Vec<(Vec<u8>, Vec<u8>)> = recs
            .iter()
            .map(|(id, data)| {
                let mut d = data.clone();
                for &p in &m.row.encrypted {
                    d = record::enc::decrypt_field_v2(&db.crypt().field_key(&m.row.id, m.row.key_fid(p)), record::enc::Bound { file_id: &m.row.id, fid: m.row.key_fid(p) }, id, p as usize, &d).expect("opens under the NFC id");
                }
                (id.clone(), d)
            })
            .collect();
        let moved_file = layout.files.iter().find(|f| f.name == file).unwrap();
        let old: Vec<(Vec<u8>, Vec<u8>)> = rows_before
            .iter()
            .filter(|r| r.ks == moved_file.old_ks)
            .map(|r| {
                let mut d = r.value.clone();
                for &p in &m.row.encrypted {
                    // (format 1: a value sealed after the file was made, and one the old build left in the clear)
                    if record::enc::is_v1(catalog::rec::field_slice(&d, p)) {
                        let nfd = text::normalize::nfd(&String::from_utf8_lossy(&r.key)).into_bytes();
                        let k = crate::field_key_v1(&root, "main", moved_file.old_ks, p);
                        d = record::enc::decrypt_field(&k, &r.key, p as usize, &d).or_else(|_| record::enc::decrypt_field(&k, &nfd, p as usize, &d)).expect("the format-1 value opens");
                    }
                }
                (text::normalize::nfc(&String::from_utf8_lossy(&r.key)).into_bytes(), d)
            })
            .collect();
        assert_eq!(dump(clear), dump(old), "{}", file);
    }
    // ORDERS, the same but for its dates, times and datetimes: digits now.  O2's time (three fraction
    // digits: the move was made past that refusal) and the invalid values of O5 stand as they were.
    let recs = db.store().range(st.files["ORDERS"].row.ks, None, None, store::Direction::Forward, None).unwrap();
    let old_dump = String::from_utf8(std::fs::read(fx.join("dump-main-ORDERS.txt")).unwrap()).unwrap();
    let want = old_dump
        .replace("\"2026-04-01\"", "\"20260401\"")
        .replace("\"07:05:00\"", "\"07050000\"")
        .replace("\"2026-04-01T05:05:00Z\"", "\"2026040105050000\"")
        .replace("\"2026-04-09\"", "\"20260409\"")
        .replace("\"2026-04-09T22:30:15.250Z\"", "\"2026040922301525\"")
        .replace("\"2026-05-01\"", "\"20260501\"")
        .replace("\"12:00:00\"", "\"12000000\"")
        .replace("\"2026-05-01T10:00:00Z\"", "\"2026050110000000\"")
        // the ref by id names the record in NFC, as the record has its id
        .replace("Cafe\u{301}", "Caf\u{e9}");
    assert_eq!(String::from_utf8(dump(recs)).unwrap(), want, "ORDERS");
    // The ISO view of the moved values is the ISO they were (a fraction of 250 thousandths is 25 hundredths).
    let tp = catalog::rules::Temporal::of(&st.files["ORDERS"]);
    let o1 = db.store().get(st.files["ORDERS"].row.ks, b"O1").unwrap().unwrap();
    let shown = tp.to_iso(&o1).unwrap();
    assert_eq!(String::from_utf8(record::encode_line(b"O1", &shown)).unwrap(), old_dump.lines().next().unwrap().to_string() + "\n");
    assert!(db.catalog().verify_indexes("ORDERS").unwrap().is_empty(), "{:?}", db.catalog().verify_indexes("ORDERS"));
    // The next position of ORDERS is past every position it has had; the next field id too.
    let orders = st.files["ORDERS"].def.as_ref().unwrap();
    assert!(orders.next_pos > orders.fields.iter().map(|f| f.pos).max().unwrap());
    assert!(orders.next_field_id > orders.fields.iter().map(|f| f.id).max().unwrap());
}

#[test]
fn opening_the_system_database_moves_it_and_a_second_open_writes_nothing() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("system"));
    let key = c.key("system");
    let rows_before = all_rows(&paths.data, &key);
    let original = c.four("system");
    // The first open moves it (and may write what opening a catalog writes).
    drop(Database::open(&paths.base, &c.master()).unwrap());
    assert_eq!(format_of(&paths.data, &key), FORMAT);
    let backup = c.base("system.format1");
    assert_eq!(std::fs::read(backup.join("system.key")).unwrap(), original[1]);
    assert_eq!(std::fs::read(backup.join("system.wal-archive")).unwrap(), original[3]);
    assert_eq!(all_rows(&backup.join("system.wmv"), &key), rows_before);
    // Every row of the old file is in the new one where the layout puts it (the open may have
    // added rows of its own): the tokens, agent approvals and the helper's records have their own
    // keyspaces, the settings and users keep theirs, and nothing is quarantined.
    let after = all_rows(&paths.data, &key);
    let old_file = RawFile::open(&backup.join("system.wmv"), &key, Access::ReadOnly).unwrap();
    let layout = Layout::read(&old_file, true).unwrap();
    let mut by_kind: BTreeMap<Keyspace, usize> = BTreeMap::new();
    for r in &rows_before {
        match layout.route(r.clone()) {
            Routed::Put(x) => {
                assert!(after.contains(&x), "lost {:?} of keyspace {}", r.key, r.ks);
                *by_kind.entry(x.ks).or_insert(0) += 1;
            }
            // the settings and the state are read into their records (SYS_SETTINGS, the state keyspaces, SETTINGS_HOLDING)
            Routed::Consumed if r.ks == 4 => {}
            other => panic!("{:?} of keyspace {} was not carried: {:?}", r.key, r.ks, other),
        }
    }
    assert!(by_kind.get(&ks::USERS).copied().unwrap_or(0) >= 5, "the users: {:?}", by_kind);
    assert!(by_kind.contains_key(&ks::TOKENS), "the fixture's tokens are in TOKENS: {:?}", by_kind);
    assert!(after.iter().all(|r| r.ks != ks::QUARANTINE), "nothing of the system database is quarantined");
    // The second open: no frame, no audit entry, the data file's bytes unchanged.
    let (data, key_file, archive_bytes) = (std::fs::read(&paths.data).unwrap(), std::fs::read(&paths.key).unwrap(), std::fs::read(&paths.archive).unwrap());
    let entries = RawFile::open(&paths.audit, &audit::file_key(&key), Access::ReadOnly).unwrap().keyspaces().unwrap();
    drop(Database::open(&paths.base, &c.master()).unwrap());
    assert_eq!(std::fs::read(&paths.data).unwrap(), data, "the data file's bytes");
    assert_eq!(std::fs::read(&paths.archive).unwrap(), archive_bytes, "no archive frame");
    assert_eq!(std::fs::read(&paths.key).unwrap(), key_file);
    assert_eq!(RawFile::open(&paths.audit, &audit::file_key(&key), Access::ReadOnly).unwrap().keyspaces().unwrap(), entries, "no audit entry");
    // And `migrate` on it says there is nothing to do.
    assert!(matches!(migrate_database(&paths.base, &c.master(), false, &Options::default()), Ok(Outcome::Current)));
    let p = plan(&paths, "system", &key, &Options::default()).unwrap();
    assert!(p.render().contains("nothing to move"));
}

#[test]
fn blocker_is_refused_with_both_reasons_by_an_ordinary_open_and_stays_format_1() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("blocker"));
    let key = c.key("blocker");
    let (original, listing) = (c.four("blocker"), c.listing());
    let e = Database::open(&paths.base, &c.master()).err().expect("refused");
    let text = e.to_string();
    assert!(matches!(e, Error::Refused { .. }), "{}", text);
    assert!(text.contains("multi2 field outside any group") && text.contains("fraction digits"), "{}", text);
    assert!(text.contains("nothing was changed"), "{}", text);
    assert_eq!(c.four("blocker"), original);
    assert_eq!(c.listing(), listing, "no .new file, no backup directory");
    assert_eq!(format_of(&paths.data, &key), 1);
    // The refusal is repeatable.
    assert!(matches!(Database::open(&paths.base, &c.master()), Err(Error::Refused { .. })));
}

#[test]
fn too_little_free_space_refuses_with_the_numbers_and_changes_nothing() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("system"));
    let key = c.key("system");
    let original = c.four("system");
    let opts = Options { free_override: Some(1000), ..Options::default() };
    let p = plan(&paths, "system", &key, &opts).unwrap();
    let msg = p.space_error.clone().expect("the dry run says so");
    assert!(msg.contains("1000 are free") && msg.contains(&p.space.total().to_string()), "{}", msg);
    assert!(!p.can_move());
    match migrate_database(&paths.base, &c.master(), false, &opts) {
        Err(Error::Refused { reasons, .. }) => assert!(reasons.iter().any(|r| r.contains("not enough free space")), "{:?}", reasons),
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert_eq!(c.four("system"), original);
    assert!(!exists(&Names::of(&paths).data_new));
}

#[test]
fn a_backup_directory_that_is_not_a_copy_is_never_touched() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("system"));
    let original = c.four("system");
    let backup = c.base("system.format1");
    std::fs::create_dir(&backup).unwrap();
    std::fs::write(backup.join("system.wmv"), b"somebody's notes").unwrap();
    match migrate_database(&paths.base, &c.master(), false, &Options::default()) {
        Err(Error::Refused { reasons, .. }) => assert!(reasons.iter().any(|r| r.contains("is not a copy")), "{:?}", reasons),
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert_eq!(c.four("system"), original);
    assert_eq!(std::fs::read(backup.join("system.wmv")).unwrap(), b"somebody's notes");
}

#[test]
fn a_backup_that_is_a_copy_is_reused_and_a_partial_build_is_replaced() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("system"));
    let key = c.key("system");
    let rows_before = all_rows(&paths.data, &key);
    // Debris of a build that never reached the commit, and an identical backup from an earlier go.
    let n = Names::of(&paths);
    std::fs::write(&n.data_new, b"half a file").unwrap();
    std::fs::write(&n.archive_new, b"half").unwrap();
    std::fs::create_dir(&n.partial).unwrap();
    std::fs::write(n.partial.join("system.key"), b"x").unwrap();
    std::fs::create_dir(&n.backup).unwrap();
    for (src, _) in four_files(&paths) {
        std::fs::copy(src, n.backup.join(src.file_name().unwrap())).unwrap();
    }
    let moved = match migrate_database(&paths.base, &c.master(), false, &Options::default()).unwrap() {
        Outcome::Moved(r) => r,
        other => panic!("{:?}", other),
    };
    assert!(!moved.resumed, "the debris was not a whole build");
    assert_eq!(format_of(&paths.data, &key), FORMAT);
    // (the 8 settings rows become the settings record, the archive position, a lock-out record, two second-factor steps and
    // the holding record of main's switches: 6 rows; and the two rows the move adds: the database's id and the move record)
    assert_eq!(all_rows(&paths.data, &key).len(), rows_before.len() - 8 + 6 + 2, "every row of the system database has its place");
    assert_eq!(all_rows(&n.backup.join("system.wmv"), &key), rows_before);
    assert!(!exists(&n.data_new) && !exists(&n.archive_new) && !exists(&n.partial));
}

// ---- helpers that make the states a crash or an old build leaves ------------------------------

enum V1Frame {
    Commit,
    Abort(u64),
}

/// Appends a FORMAT-1 frame (no operations in a commit) to the archive as the previous build
/// wrote it; gives its number.
fn v1_append(path: &Path, key: &SecretKey, frame: V1Frame) -> u64 {
    use std::io::Write;
    let head = archive::legacy_head(path, key).unwrap();
    let seq = head.last_seq + 1;
    let mut plain = Vec::new();
    plain.extend_from_slice(&seq.to_be_bytes());
    plain.extend_from_slice(&(seq * 10).to_be_bytes());
    match frame {
        V1Frame::Commit => {
            plain.push(1);
            plain.extend_from_slice(&head.head);
            plain.extend_from_slice(&0u32.to_be_bytes());
        }
        V1Frame::Abort(n) => {
            plain.push(2);
            plain.extend_from_slice(&head.head);
            plain.extend_from_slice(&n.to_be_bytes());
        }
    }
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    let mut ad = b"tfmd archive frame v1".to_vec();
    ad.extend_from_slice(&seq.to_be_bytes());
    ad.extend_from_slice(&head.head);
    let sealed = crypto::seal(key, &ad, &plain);
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(&(sealed.len() as u32).to_be_bytes()).unwrap();
    f.write_all(&sealed).unwrap();
    f.sync_all().unwrap();
    seq
}

/// The data file of a format-1 database applies frame `seq` (as the previous build did).
fn v1_apply(data: &Path, key: &SecretKey, seq: u64) {
    RawFile::open(data, key, Access::ReadWrite).unwrap().set_format(FORMAT).unwrap();
    {
        let s = SqlStore::open(data, Some(key)).unwrap();
        // (format 1 kept the position in its settings keyspace, 4, under `archive.seq`)
        let mut b = Batch::new();
        b.put(catalog::legacy::V1_SETTINGS, catalog::legacy::V1_ARCHIVE_SEQ, &seq.to_be_bytes());
        store::Store::batch(&s, b).unwrap();
    }
    RawFile::open(data, key, Access::ReadWrite).unwrap().set_format(1).unwrap();
}

fn sample_entry(name: &str) -> Entry {
    Entry {
        time_ms: 1,
        session: 0,
        actor: "system".into(),
        client: "local".into(),
        database: name.to_string(),
        file: 0,
        record_id: b"x".to_vec(),
        fields: Vec::new(),
        action: Action::KeyEvent,
        outcome: AuditOutcome::Success,
        before: None,
        after: None,
    }
}

fn stamp_bytes(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap()
}

/// What a crash right after the commit leaves: format-2 data, the OLD journals still in place, the
/// new ones beside them as `.new`, and the marker that vouches for them.
fn after_commit_state(c: &Copy, name: &str) -> Paths {
    let paths = Paths::of(&c.base(name));
    let n = Names::of(&paths);
    match migrate_database(&paths.base, &c.master(), false, &Options::default()).unwrap() {
        Outcome::Moved(_) => {}
        other => panic!("{:?}", other),
    }
    std::fs::rename(&paths.audit, &n.audit_new).unwrap();
    std::fs::rename(&paths.archive, &n.archive_new).unwrap();
    std::fs::copy(n.backup.join(paths.audit.file_name().unwrap()), &paths.audit).unwrap();
    std::fs::copy(n.backup.join(paths.archive.file_name().unwrap()), &paths.archive).unwrap();
    // the key file too: the old one (version 1) in place, the new one (version 2) beside it
    std::fs::rename(&paths.key, &n.key_new).unwrap();
    std::fs::copy(n.backup.join(paths.key.file_name().unwrap()), &paths.key).unwrap();
    let _ = std::fs::remove_file(keyfile::prev_path(&paths));
    write_ready(&paths, &n, &[file_digest(&paths.data).unwrap(), file_digest(&n.archive_new).unwrap(), file_digest(&n.audit_new).unwrap(), file_digest(&n.key_new).unwrap()]).unwrap();
    paths
}

/// What a crash between the publication of the backup and the commit leaves: the old four files
/// in place, the backup, the three `.new` files and the marker.
fn before_commit_state(c: &Copy, name: &str) -> Paths {
    let paths = after_commit_state(c, name);
    let n = Names::of(&paths);
    std::fs::rename(&paths.data, &n.data_new).unwrap();
    std::fs::copy(n.backup.join(paths.data.file_name().unwrap()), &paths.data).unwrap();
    paths
}

// ---- finding 1: the audit journal's last anchor -----------------------------------------------

#[test]
fn a_database_whose_last_commit_has_no_audit_entries_moves_and_opens() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("system"));
    let key = c.key("system");
    let head = archive::legacy_head(&paths.archive, &key).unwrap();
    // The old build anchored the last frame in the audit journal ...
    {
        let j = AuditJournal::open(&paths.audit, &key).unwrap();
        j.append(&[AuditJournal::anchor_entry(&sample_entry("system"), head.last_seq, &head.head)]).unwrap();
    }
    // ... and then made one more commit that carries no audit entries (no anchor is written).
    let seq = v1_append(&paths.archive, &key, V1Frame::Commit);
    v1_apply(&paths.data, &key, seq);
    let anchored = AuditJournal::open(&paths.audit, &key).unwrap().last_anchor().unwrap().unwrap().0;
    assert_eq!((anchored, seq), (head.last_seq, head.last_seq + 1), "the journal's last anchor is a frame before the archive's last");
    // The move opens it, and so does every later open.
    for _ in 0..2 {
        let db = Database::open(&paths.base, &c.master()).unwrap();
        assert_eq!(db.journals().archive.base_seq(), seq);
        let (frame, hash) = db.journals().audit.last_anchor().unwrap().unwrap();
        assert_eq!((frame, Some(hash)), (seq, db.journals().archive.hash_of(seq).unwrap()));
        db.verify_audit().unwrap();
    }
}

// ---- finding 3: an archive that ends in an aborted commit -------------------------------------

#[test]
fn an_archive_ending_in_an_aborted_commit_moves_and_continues_from_the_last_applied_commit() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("system"));
    let key = c.key("system");
    let before = archive::legacy_head(&paths.archive, &key).unwrap();
    let refused = v1_append(&paths.archive, &key, V1Frame::Commit);
    let abort = v1_append(&paths.archive, &key, V1Frame::Abort(refused));
    let p = plan(&paths, "system", &key, &Options::default()).unwrap();
    assert!(p.refusals.is_empty() && p.can_move(), "{:?}", p.refusals);
    let h = p.archive.clone().unwrap();
    assert_eq!((h.last_seq, h.live_seq, h.live_head), (abort, before.last_seq, before.head));
    assert!(p.render().contains("2 frame(s) at its end"), "{}", p.render());
    let db = Database::open(&paths.base, &c.master()).unwrap();
    assert_eq!((db.journals().archive.base_seq(), db.journals().archive.base_hash()), (before.last_seq, before.head));
    db.verify_audit().unwrap();
    drop(db);
    // A commit that is NOT aborted and not applied is still the stop between archiving and applying.
    let c2 = Copy::new().unwrap();
    let paths2 = Paths::of(&c2.base("system"));
    v1_append(&paths2.archive, &c2.key("system"), V1Frame::Commit);
    let p = plan(&paths2, "system", &c2.key("system"), &Options::default()).unwrap();
    assert!(p.refusals.iter().any(|r| r.contains("stopped between archiving and applying")), "{:?}", p.refusals);
}

// ---- finding 2: the marker, and what is trusted after a crash --------------------------------

#[test]
fn what_a_crash_after_the_commit_left_is_finished_only_when_the_marker_vouches_for_it() {
    let Some(c) = Copy::new() else { return };
    let key = c.key("system");
    let paths = after_commit_state(&c, "system");
    let n = Names::of(&paths);
    assert_eq!(archive::declared_version(&paths.archive).unwrap(), 1);
    assert_eq!(keyfile::version_of(&std::fs::read(&paths.key).unwrap()), Some(1));
    assert!(finish_pending(&paths, &key, &c.master()).unwrap());
    assert_eq!(archive::declared_version(&paths.archive).unwrap(), 3);
    assert_eq!(keyfile::version_of(&std::fs::read(&paths.key).unwrap()), Some(2), "the key file took its place too");
    assert!(exists(&keyfile::prev_path(&paths)), "and the one it replaced is kept until the next successful open");
    assert_eq!(format_of(&paths.audit, &audit::file_key(&key)), FORMAT);
    assert!(!exists(&n.archive_new) && !exists(&n.audit_new) && !exists(&n.key_new) && !exists(&n.ready), "{:?}", c.listing());
    assert!(!finish_pending(&paths, &key, &c.master()).unwrap(), "nothing is left to do");
    Database::open(&paths.base, &c.master()).unwrap().verify_audit().unwrap();

    // Each of these leaves the old journals untouched and says which file it does not trust.
    type Damage = fn(&Paths, &Names);
    let damages: [(&str, Damage); 5] = [
        ("a torn audit.new", |_, n| {
            let len = std::fs::metadata(&n.audit_new).unwrap().len();
            std::fs::OpenOptions::new().write(true).open(&n.audit_new).unwrap().set_len(len - 4096).unwrap();
        }),
        ("a torn archive.new", |_, n| {
            let len = std::fs::metadata(&n.archive_new).unwrap().len();
            std::fs::OpenOptions::new().write(true).open(&n.archive_new).unwrap().set_len(len - 5).unwrap();
        }),
        ("no marker", |_, n| std::fs::remove_file(&n.ready).unwrap()),
        ("a damaged marker", |_, n| std::fs::write(&n.ready, b"tfmd move-ready 1\ndata 00\n").unwrap()),
        ("an archive.new of another move", |paths, n| {
            // A whole, matching marker, and an archive that does not continue the old one.
            std::fs::remove_file(&n.archive_new).unwrap();
            let key = SecretKey::from_bytes(&[3; 32]);
            drop(Archive::create_continuing(&n.archive_new, &key, 0, [7; 32]).unwrap());
            std::fs::remove_file(&n.ready).unwrap();
            write_ready(paths, n, &[file_digest(&paths.data).unwrap(), file_digest(&n.archive_new).unwrap(), file_digest(&n.audit_new).unwrap(), file_digest(&n.key_new).unwrap()]).unwrap();
        }),
    ];
    for (what, damage) in damages {
        let c = Copy::new().unwrap();
        let key = c.key("system");
        let paths = after_commit_state(&c, "system");
        let n = Names::of(&paths);
        damage(&paths, &n);
        let (audit_before, archive_before) = (stamp_bytes(&paths.audit), stamp_bytes(&paths.archive));
        let e = finish_pending(&paths, &key, &c.master()).err().unwrap_or_else(|| panic!("{}: was adopted", what));
        let text = e.to_string();
        assert!(text.contains(".new") || text.contains("move-ready"), "{}: {}", what, text);
        assert_eq!((stamp_bytes(&paths.audit), stamp_bytes(&paths.archive)), (audit_before, archive_before), "{}: a journal was replaced", what);
        assert!(Database::open(&paths.base, &c.master()).is_err(), "{}: the database opened on a mixed set", what);
    }
}

#[test]
fn a_format_2_database_with_a_format_1_archive_and_no_new_one_gets_its_archive_built_again() {
    let Some(c) = Copy::new() else { return };
    let key = c.key("system");
    let paths = after_commit_state(&c, "system");
    let n = Names::of(&paths);
    let head = archive::legacy_head(&paths.archive, &key).unwrap();
    std::fs::remove_file(&n.archive_new).unwrap();
    // The marker no longer matters to the archive: it is built from the old one's head.
    assert!(finish_pending(&paths, &key, &c.master()).unwrap());
    let a = Archive::open_read_only(&paths.archive, &key).unwrap();
    assert_eq!((a.base_seq(), a.base_hash(), a.last_seq()), (head.live_seq, head.live_head, head.live_seq));
    // And `wmv db migrate` on such a database does not answer "current" and leave it unopenable.
    let c2 = Copy::new().unwrap();
    let paths2 = after_commit_state(&c2, "system");
    std::fs::remove_file(Names::of(&paths2).archive_new).unwrap();
    assert!(matches!(migrate_database(&paths2.base, &c2.master(), false, &Options::default()), Ok(Outcome::Current)));
    assert_eq!(archive::declared_version(&paths2.archive).unwrap(), 3);
    Database::open(&paths2.base, &c2.master()).unwrap().verify_audit().unwrap();
}

#[test]
fn a_resumed_move_trusts_only_new_files_the_marker_vouches_for() {
    let Some(c) = Copy::new() else { return };
    let paths = before_commit_state(&c, "system");
    let key = c.key("system");
    let rows = all_rows(&Names::of(&paths).data_new, &key);
    match migrate_database(&paths.base, &c.master(), false, &Options::default()).unwrap() {
        Outcome::Moved(r) => assert!(r.resumed, "whole and vouched for: the move is finished, not built again"),
        other => panic!("{:?}", other),
    }
    assert_eq!(all_rows(&paths.data, &key), rows);
    Database::open(&paths.base, &c.master()).unwrap().verify_audit().unwrap();

    // A torn audit.new: the marker does not match it, nothing is adopted, the move is built again.
    type Damage = fn(&Names);
    let damages: [(&str, Damage); 3] = [
        ("a torn audit.new", |n| {
            let len = std::fs::metadata(&n.audit_new).unwrap().len();
            std::fs::OpenOptions::new().write(true).open(&n.audit_new).unwrap().set_len(len - 4096).unwrap();
        }),
        ("no marker", |n| std::fs::remove_file(&n.ready).unwrap()),
        ("a damaged marker", |n| std::fs::write(&n.ready, b"half").unwrap()),
    ];
    for (what, damage) in damages {
        let c = Copy::new().unwrap();
        let paths = before_commit_state(&c, "system");
        damage(&Names::of(&paths));
        match migrate_database(&paths.base, &c.master(), false, &Options::default()).unwrap() {
            Outcome::Moved(r) => assert!(!r.resumed, "{}: adopted", what),
            other => panic!("{}: {:?}", what, other),
        }
        let db = Database::open(&paths.base, &c.master()).unwrap();
        db.verify_audit().unwrap();
        assert_eq!(c.listing().iter().filter(|f| f.contains(".new") || f.contains("move-ready") || f.contains(".partial")).count(), 0, "{}: {:?}", what, c.listing());
    }
}

#[test]
fn delete_and_create_of_the_same_name_never_adopts_dead_journals() {
    let Some(c) = Copy::new() else { return };
    let paths = after_commit_state(&c, "system");
    let n = Names::of(&paths);
    // A delete that knows only the four files leaves the move's debris behind.
    for p in paths.all() {
        std::fs::remove_file(p).unwrap();
    }
    let e = Database::create(&paths.base, &c.master()).err().expect("refused");
    assert!(matches!(e, Error::Exists(_)), "{}", e);
    assert!(!paths.data.exists(), "nothing was made");
    // `remove_all` refuses while the old files the move kept are there, and removes nothing.
    let e = paths.remove_all().unwrap_err();
    assert!(e.contains("system.format1"), "{}", e);
    assert!(exists(&n.audit_new) && exists(&n.archive_new) && exists(&n.key_new) && exists(&n.ready) && exists(&n.backup));
    // Asked to remove those too, it removes the debris and the backup.
    paths.remove_all_and_backup().unwrap();
    assert!(!exists(&n.audit_new) && !exists(&n.archive_new) && !exists(&n.key_new) && !exists(&n.ready) && !exists(&n.backup), "{:?}", c.listing());
    let db = Database::create(&paths.base, &c.master()).unwrap();
    db.verify_audit().unwrap();
    assert_eq!(db.journals().archive.base_seq(), 0);
    drop(db);
    let archive_bytes = stamp_bytes(&paths.archive);

    // Even if the debris is there, a format-2 database does not take it: the journals in place
    // are not the old format-1 ones.
    std::fs::write(&n.audit_new, b"dead").unwrap();
    std::fs::write(&n.archive_new, b"dead").unwrap();
    std::fs::write(&n.ready, b"dead").unwrap();
    let key = keyfile::read_v2(&paths, &c.master()).unwrap().db_key.key().clone();
    assert!(!finish_pending(&paths, &key, &c.master()).unwrap());
    assert_eq!(stamp_bytes(&paths.archive), archive_bytes);
    assert!(exists(&n.audit_new) && exists(&n.archive_new), "left alone, not adopted and not deleted");
    // `remove_all` clears the debris when there is no backup directory.
    paths.remove_all().unwrap();
    assert!(!paths.any_exists() && !exists(&n.audit_new) && !exists(&n.archive_new) && !exists(&n.ready));
}

// ---- finding 4: who runs the move -------------------------------------------------------------

#[test]
fn the_automatic_move_is_refused_to_a_user_who_does_not_own_the_files() {
    let e = foreign_owner_check(Some(0), 1000, "main").unwrap_err();
    assert!(e.contains("wmv db migrate main") && e.contains("uid 1000") && e.contains("uid 0"), "{}", e);
    assert!(foreign_owner_check(Some(1000), 1000, "main").is_ok());
    assert!(foreign_owner_check(None, 1000, "main").is_ok(), "the system does not say: not refused");
    // For this process and its own files, the check passes.
    let Some(c) = Copy::new() else { return };
    refuse_foreign_owner(&Paths::of(&c.base("system")), "system").unwrap();
}

// ---- low findings ----------------------------------------------------------------------------

#[test]
fn a_link_in_place_of_a_database_file_is_refused_by_the_check() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("system"));
    let key = c.key("system");
    let elsewhere = c.root.join("elsewhere.wmv");
    std::fs::rename(&paths.data, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &paths.data).unwrap();
    let e = plan(&paths, "system", &key, &Options::default()).err().expect("refused");
    assert!(e.to_string().contains("symbolic link") && e.to_string().contains("system.wmv"), "{}", e);
    assert!(migrate_database(&paths.base, &c.master(), false, &Options::default()).is_err());
    assert!(std::fs::symlink_metadata(&paths.data).unwrap().file_type().is_symlink(), "left as it was");
}

#[test]
fn a_file_that_cannot_be_read_is_an_error_not_a_size_of_zero() {
    assert_eq!(len_of(Path::new("/nonexistent-wmv-dir/x")).unwrap(), 0, "absent is empty");
    // A path under a file is not "absent": the system says why.
    assert!(len_of(Path::new("/dev/null/x")).is_err());
}

#[test]
fn a_missing_free_space_reading_is_said_not_skipped() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("system"));
    let p = plan(&paths, "system", &c.key("system"), &Options::default()).unwrap();
    if p.free.is_none() {
        assert!(p.notes.iter().any(|n| n.contains("free space") && n.contains("could not be read")), "{:?}", p.notes);
    }
    assert!(p.free.is_some() || p.render().contains("cannot be read"));
}

#[test]
fn a_digest_of_a_file_changes_with_any_byte_and_a_whole_marker_round_trips() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("system"));
    let n = Names::of(&paths);
    let d = [file_digest(&paths.data).unwrap(), file_digest(&paths.key).unwrap(), file_digest(&paths.audit).unwrap(), file_digest(&paths.archive).unwrap()];
    assert!(d[0] != d[1] && d[1] != d[2] && d[2] != d[3]);
    let copy = c.root.join("copy");
    std::fs::copy(&paths.key, &copy).unwrap();
    assert_eq!(file_digest(&copy).unwrap(), d[1]);
    let mut b = std::fs::read(&copy).unwrap();
    b[3] ^= 1;
    std::fs::write(&copy, &b).unwrap();
    assert!(file_digest(&copy).unwrap() != d[1]);
    write_ready(&paths, &n, &d).unwrap();
    assert!(matches!(read_ready(&n).unwrap(), Ready::Whole(x) if x == d));
    assert!(write_ready(&paths, &n, &d).is_err(), "a marker is never overwritten");
    let text = std::fs::read(&n.ready).unwrap();
    std::fs::write(&n.ready, &text[..text.len() - 6]).unwrap();
    assert!(matches!(read_ready(&n).unwrap(), Ready::Damaged), "a torn marker is not whole");
}

// ---- finding 6: replay from the format-1 backup ----------------------------------------------

#[test]
fn replay_from_the_format_1_backup_reaches_what_the_live_database_holds() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("system"));
    let key = c.key("system");
    {
        let db = Database::open(&paths.base, &c.master()).unwrap();
        for i in 0..3u8 {
            let mut b = Batch::new();
            let mut o = settings::Overrides::new();
            o.set(settings::find("elevate_window_seconds").unwrap(), settings::Value::Num(100 + i as u64));
            b.put(ks::SYS_SETTINGS, settings::KEY, &o.encode(settings::Scope::System));
            db.commit(b, &[]).unwrap();
        }
    }
    // The base: a COPY of the backup's data file, still format 1 (an old build opens the original).
    let base = c.root.join("base.wmv");
    std::fs::copy(Names::of(&paths).backup.join("system.wmv"), &base).unwrap();
    assert_eq!(format_of(&base, &key), 1);
    // The journal's replay refuses a base in the old layout; `replay` here moves a copy first, by
    // the transform the move made, so the frames of the new archive apply to what they were made on.
    assert!(matches!(archive::replay(&base, &key, &paths.archive, archive::Until::End), Err(journal::JournalError::Store(store::Error::OldFormat(1)))));
    // (the names, and the number of old audit entries the move record keeps, are read from the kept files)
    let source = Paths::of(&Names::of(&paths).backup.join("system"));
    let applied = replay(&base, &key, &paths.archive, archive::Until::End, true, &source, None).unwrap();
    assert!(applied.batches >= 3, "{:?}", applied);
    assert_eq!(format_of(&base, &key), FORMAT, "the copy was moved first");
    assert_eq!(all_rows(&base, &key), all_rows(&paths.data, &key), "replay from the backup equals the live database");
    assert_eq!(format_of(&Names::of(&paths).backup.join("system.wmv"), &key), 1, "the kept original is untouched");
}

// ---- stage S2: the layout --------------------------------------------------------------------

/// Writes rows into a FORMAT-1 data file (as the previous build would have), keeping it format 1.
fn v1_put(data: &Path, key: &SecretKey, rows: &[(Keyspace, &[u8], &[u8])]) {
    RawFile::open(data, key, Access::ReadWrite).unwrap().set_format(FORMAT).unwrap();
    {
        let s = SqlStore::open(data, Some(key)).unwrap();
        let mut b = Batch::new();
        for (k, id, v) in rows {
            b.put(*k, id, v);
        }
        store::Store::batch(&s, b).unwrap();
    }
    RawFile::open(data, key, Access::ReadWrite).unwrap().set_format(1).unwrap();
}

fn get_row(path: &Path, key: &SecretKey, k: Keyspace, id: &[u8]) -> Option<Vec<u8>> {
    RawFile::open(path, key, Access::ReadOnly).unwrap().get(k, id).unwrap()
}

#[test]
fn the_dry_run_lists_each_dropped_alias_with_every_place_that_names_it() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    v1_put(
        &paths.data,
        &key,
        &[
            (7, b"v/00000001/src/greet", b"print 'CUSTOMERS'; x = COMPANY"),
            (7, b"v/00000002/file/query/q1", b"{\"sentence\":\"LIST customers company\"}"),
            (7, b"v/00000002/src/unrelated", b"print 'a company of friends'"),
            (7, b"job/nightly", b"{\"args\":\"CUSTOMERS COMPANY\"}"),
        ],
    );
    let plan = plan(&paths, "main", &key, &Options::default()).unwrap();
    let l = plan.layout.as_ref().unwrap();
    let a: Vec<&layout::DroppedAlias> = l.files.iter().flat_map(|f| f.aliases.iter()).collect();
    assert_eq!(a.len(), 1);
    assert_eq!((a[0].file.as_str(), a[0].field.as_str(), a[0].alias.as_str()), ("CUSTOMERS", "NAME", "COMPANY"));
    // Both the file and the alias are named in each: the program, the query, the job - and the
    // other program names neither as a whole word pair.
    let r = &a[0].referrers;
    for want in ["deployed program greet (version 1)", "deployed project file query/q1 (version 2)", "job nightly"] {
        assert!(r.iter().any(|x| x == want), "{} is not among {:?}", want, r);
    }
    assert!(!r.iter().any(|x| x.contains("unrelated")), "{:?}", r);
    let text = plan.render();
    assert!(text.contains("aliases dropped (1)") && text.contains("CUSTOMERS alias COMPANY of NAME"), "{}", text);
    assert!(text.contains("named by: deployed program greet (version 1)"), "{}", text);
    assert!(text.contains("keyspaces (format 1, and what each becomes in format 3):") && text.contains("FILES"), "{}", text);
}

#[test]
fn saved_lists_programs_and_unknown_rows_go_to_their_own_keyspaces() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    let hdr: &[u8] = br#"{"file":"ORDERS","count":2,"created_ms":1}"#;
    let mut chunk = Vec::new();
    for id in ["O1", "O2"] {
        chunk.extend_from_slice(&(id.len() as u32).to_be_bytes());
        chunk.extend_from_slice(id.as_bytes());
    }
    v1_put(
        &paths.data,
        &key,
        &[
            (6, b"h\0ann\0open.orders", hdr),
            (6, b"c\0ann\0open.orders\0\0\0\0\0", &chunk),
            (6, b"h\0ann\0plain", hdr),
            (7, b"meta", br#"{"live":1,"latest":1}"#),
            (7, b"v/00000001/meta", b"{\"version\":1}"),
            (7, b"v/00000001/src/greet", b"print 1"),
            (7, b"v/00000001/file/query/q1", b"{}"),
            (7, b"v/00000001/frozen", b"{}"),
            (7, b"appr/greet", b"{}"),
            (7, b"job/nightly", b"{\"id\":\"nightly\"}"),
            (7, b"policy/nightly", b"{}"),
            (7, b"run/nightly/000000000001", b"{}"),
            (7, b"aud/shop", b"{}"),
            (7, b"tbl\x01layout\x01shop", b"{}"),
            (7, b"appkey", b"sealed"),
            (7, b"bulk/u1", b"sealed"),
            (7, b"bulkmeta/u1", b"{}"),
            (7, b"bulkrows/r1", b"sealed"),
            (7, b"bulkrowsexp/r1", b"1"),
            (7, b"bulkplan/p1", b"1"),
            (7, b"zzz/unknown", b"?"),
            (4, b"not-a-setting", b"1"),
            (99, b"stray", b"x"),
        ],
    );
    let opts = Options { ignore_refusals: true, ..Options::default() };
    let moved = match migrate_database(&paths.base, &c.master(), false, &opts).unwrap() {
        Outcome::Moved(r) => r,
        other => panic!("{:?}", other),
    };
    let at = |k: Keyspace, id: &[u8]| get_row(&paths.data, &key, k, id);
    // a dot in a list's name is written `_`, in its header and in its chunks; the lists are listed
    assert_eq!(at(ks::LIST_HEADERS, b"ann\0open_orders").as_deref(), Some(hdr));
    assert_eq!(at(ks::LIST_CHUNKS, b"ann\0open_orders\0\0\0\0\0").as_deref(), Some(chunk.as_slice()));
    assert!(at(ks::LIST_HEADERS, b"ann\0plain").is_some());
    // (the fixture holds one saved list with a dot already: dev's open.list)
    assert!(moved.layout_text.contains("saved lists renamed (2)") && moved.layout_text.contains("ann: open.orders -> open_orders") && moved.layout_text.contains("dev: open.list -> open_list"), "{}", moved.layout_text);
    // each record of the programs keyspace is in the keyspace of its kind, under its own key
    for (k, id) in [
        (ks::DEPLOYMENT, &b"meta"[..]),
        (ks::DEPLOY_VERSIONS, b"v/00000001/meta"),
        (ks::PROGRAMS, b"v/00000001/src/greet"),
        (ks::PROJECT_FILES, b"v/00000001/file/query/q1"),
        (ks::DEPLOY_FROZEN, b"v/00000001/frozen"),
        (ks::TRUST, b"appr/greet"),
        (ks::JOBS, b"job/nightly"),
        (ks::JOB_POLICIES, b"policy/nightly"),
        (ks::JOB_RUNS, b"run/nightly/000000000001"),
        (ks::APP_AUDIENCES, b"aud/shop"),
        (ks::APP_VIEWS, b"tbl\x01layout\x01shop"),
        (ks::BULK_UNDO_META, b"bulkmeta/u1"),
        (ks::BULK_PLANS_USED, b"bulkplan/p1"),
    ] {
        assert!(at(k, id).is_some(), "{} {:?}", ks::info_of(k).unwrap().name, String::from_utf8_lossy(id));
    }
    // What format 1 sealed or made against its stored bytes is expired, listed, and kept whole in QUARANTINE: the
    // sealed undo rows, the rows of a pending plan (and when they expire) and the sealed app key.  An undo is
    // refused as expired.
    for (k, id) in [(ks::BULK_UNDO, &b"bulk/u1"[..]), (ks::BULK_PLAN_ROWS, b"bulkrows/r1"), (ks::BULK_PLAN_ROWS_EXPIRY, b"bulkrowsexp/r1")] {
        assert!(at(k, id).is_none(), "{} {:?} is not carried", ks::info_of(k).unwrap().name, String::from_utf8_lossy(id));
        let mut q = 7u32.to_be_bytes().to_vec();
        q.extend_from_slice(id);
        assert!(at(ks::QUARANTINE, &q).is_some(), "{:?} is kept whole in QUARANTINE", String::from_utf8_lossy(id));
    }
    let mut q = 7u32.to_be_bytes().to_vec();
    q.extend_from_slice(b"appkey");
    assert!(at(ks::QUARANTINE, &q).is_some(), "the old app key is kept whole in QUARANTINE");
    let meta = String::from_utf8(at(ks::BULK_UNDO_META, b"bulkmeta/u1").unwrap()).unwrap();
    assert!(meta.contains("\"expires\":0") && meta.contains("the move to storage format 2"), "{}", meta);
    assert!(moved.layout_text.contains("bulk records expired (") && moved.layout_text.contains("the undo of bulk update u1") && moved.layout_text.contains("the rows of pending bulk plan r1"), "{}", moved.layout_text);
    // what is of no kind is kept whole, and said
    let quarantined = |old: Keyspace, id: &[u8]| {
        let mut k = old.to_be_bytes().to_vec();
        k.extend_from_slice(id);
        at(ks::QUARANTINE, &k).map(|v| String::from_utf8(v).unwrap())
    };
    let q = quarantined(7, b"zzz/unknown").expect("quarantined");
    assert!(q.contains("\"kind\":\"row\"") && q.contains("\"keyspace\":7") && q.contains(&crypto::to_hex(b"?")), "{}", q);
    assert!(quarantined(4, b"not-a-setting").is_some(), "a setting of no known kind");
    assert!(quarantined(99, b"stray").is_some(), "a keyspace no file is in");
    assert!(moved.quarantined >= 3);
    // and the old keyspace 7 left nothing under its old name in the new file
    let new = RawFile::open(&paths.data, &key, Access::ReadOnly).unwrap();
    let kc = new.keyspaces().unwrap();
    assert!(kc.iter().all(|k| k.ks >= ks::FIRST_USER || ks::info_of(k.ks).is_some()));
    // the move wrote only rows that are of the kind of their keyspace
    for k in kc.iter().filter(|k| k.ks < ks::FIRST_USER) {
        for_each_row(&new, k.ks, &mut |r| {
            assert!(ks::check_put(r.ks, &r.key, &r.value).is_ok(), "{} {:?}", r.ks, String::from_utf8_lossy(&r.key));
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn two_saved_lists_that_would_meet_refuse_the_move() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("system"));
    let key = c.key("system");
    let hdr: &[u8] = br#"{"file":"ORDERS","count":0,"created_ms":1}"#;
    v1_put(&paths.data, &key, &[(6, b"h\0ann\0a.b", hdr), (6, b"h\0ann\0a_b", hdr), (6, b"h\0bob\0a.b", hdr)]);
    let p = plan(&paths, "system", &key, &Options::default()).unwrap();
    assert!(!p.can_move());
    assert_eq!(p.refusals.len(), 1, "{:?}", p.refusals);
    assert!(p.refusals[0].contains("a.b") && p.refusals[0].contains("a_b") && p.refusals[0].contains("ann"), "{:?}", p.refusals);
    let original = c.four("system");
    assert!(matches!(migrate_database(&paths.base, &c.master(), false, &Options::default()), Err(Error::Refused { .. })));
    assert!(!exists(&Names::of(&paths).backup), "nothing was changed");
    let _ = original;
}

#[test]
fn what_cannot_be_read_is_refused_not_dropped() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    // a definition that is not JSON, and one of a file the catalog does not have
    v1_put(&paths.data, &key, &[(5, b"ORDERS", b"not json"), (5, b"GHOST", b"{\"name\":\"GHOST\"}")]);
    let p = plan(&paths, "main", &key, &Options::default()).unwrap();
    assert!(p.refusals.iter().any(|r| r.starts_with("ORDERS: its definition cannot be read")), "{:?}", p.refusals);
    // the definition of no file is kept whole
    let l = p.layout.as_ref().unwrap();
    assert!(l.orphans.iter().any(|o| String::from_utf8_lossy(&o.value).contains("a definition of no file")));
}

const DOTTED_DEF: &[u8] = br#"{"name":"A.B","description":"","id_type":"text","next_field_id":3,"fields":[{"id":1,"pos":1,"name":"X.Y","type":"text","shape":"single"},{"id":2,"pos":0,"name":"TWICE","type":"text","shape":"single","computed":{"expr":"X.Y : X.Y","mode":"virtual","refs":[1]}}],"column_lists":[{"name":"cols","columns":["X.Y"]}],"indexes":[]}"#;

#[test]
fn dotted_catalog_names_are_written_with_an_underscore_listed_and_rewritten_in_the_catalog() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    v1_put(
        &paths.data,
        &key,
        &[
            (1, b"A.B", b"40\x1d0\x1d0\x1d0\x1d"),
            (5, b"A.B", DOTTED_DEF),
            (7, b"v/00000001/src/uses", b"open 'A.B' to f\nx = CUSTOMERS->ORDERS.PLACED"),
        ],
    );
    let p = plan(&paths, "main", &key, &Options::default()).unwrap();
    let l = p.layout.as_ref().unwrap();
    let names: Vec<(&str, &str, &str)> = l.renamed_names.iter().map(|r| (r.kind, r.old.as_str(), r.new.as_str())).collect();
    for want in [("file", "A.B", "A_B"), ("field", "X.Y", "X_Y"), ("reverse name", "ORDERS.PLACED", "ORDERS_PLACED")] {
        assert!(names.contains(&want), "{:?}", names);
    }
    let reverse = l.renamed_names.iter().find(|r| r.kind == "reverse name").unwrap();
    assert!(reverse.referrers.iter().any(|x| x == "deployed program uses (version 1)"), "{:?}", reverse.referrers);
    let text = p.render();
    assert!(text.contains("names renamed") && text.contains("reverse name in CUSTOMERS: ORDERS.PLACED -> ORDERS_PLACED"), "{}", text);
    assert!(text.contains("programs named with a dot (1)") && text.contains("order.total: convert it with `wmv basic convert`"), "{}", text);
    assert!(text.contains("rewritten in the catalog: computed field TWICE of A_B") && text.contains("column list cols of A_B: X.Y was written X_Y"), "{}", text);
    // moved: the file record is A_B, its expression and column list say X_Y, the ref says the new reverse name
    let opts = Options { ignore_refusals: true, ..Options::default() };
    let moved = match migrate_database(&paths.base, &c.master(), false, &opts).unwrap() {
        Outcome::Moved(r) => r,
        other => panic!("{:?}", other),
    };
    assert!(moved.layout_text.contains("file: A.B -> A_B"), "{}", moved.layout_text);
    assert!(get_row(&paths.data, &key, ks::FILES, b"A.B").is_none());
    let rec = get_row(&paths.data, &key, ks::FILES, b"A_B").expect("the file under its new name");
    let (row, def) = catalog::filerec::decode(b"A_B", &rec).unwrap();
    let def = def.unwrap();
    assert_eq!(row.name, "A_B");
    assert!(def.field("X_Y").is_some() && def.field("X.Y").is_none());
    assert_eq!(def.field("TWICE").unwrap().computed.as_ref().unwrap().expr, "X_Y : X_Y");
    assert_eq!(def.column_lists[0].columns, vec!["X_Y"]);
    let orders = get_row(&paths.data, &key, ks::FILES, b"ORDERS").unwrap();
    assert!(String::from_utf8_lossy(&orders).contains("\"reverse\":\"ORDERS_PLACED\""));
    // the program named with a dot is carried as it was
    assert!(get_row(&paths.data, &key, ks::PROGRAMS, b"v/00000001/src/uses").is_some());
}

#[test]
fn a_rename_that_meets_another_name_refuses_the_move() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    // a file A.B beside a file A_B; and a field that would become the name of another field
    let def2 = String::from_utf8_lossy(DOTTED_DEF).replace("A.B", "A_B").replace("X.Y : X.Y", "X_Y").into_bytes();
    v1_put(&paths.data, &key, &[(1, b"A.B", b"40\x1d0\x1d0\x1d0\x1d"), (5, b"A.B", DOTTED_DEF), (1, b"A_B", b"41\x1d0\x1d0\x1d0\x1d"), (5, b"A_B", &def2)]);
    let p = plan(&paths, "main", &key, &Options::default()).unwrap();
    assert!(p.refusals.iter().any(|r| r.contains("A.B") && r.contains("A_B") && r.contains("both be named")), "{:?}", p.refusals);
    assert!(matches!(migrate_database(&paths.base, &c.master(), false, &Options::default()), Err(Error::Refused { .. })));
    assert!(!exists(&Names::of(&paths).backup), "nothing was changed");
}

// ---- the keys (stage S4) ---------------------------------------------------------------------------

/// Moves the fixture's `main` past its one refusal (O2's time, which the stage that stores times in hundredths
/// refuses: the acceptance run changes it first) and opens it.
fn moved_main(c: &Copy) -> (Paths, SecretKey, Database) {
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    let opts = Options { ignore_refusals: true, ..Options::default() };
    match migrate_database(&paths.base, &c.master(), false, &opts).unwrap() {
        Outcome::Moved(_) => {}
        other => panic!("{:?}", other),
    }
    let db = Database::open(&paths.base, &c.master()).unwrap();
    (paths, key, db)
}

#[test]
fn a_format_1_value_that_does_not_open_refuses_the_whole_move_and_is_never_quarantined() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    // C2's tax id, with one character of its sealed text changed (a damaged file, a replaced key file)
    let c2 = get_row(&paths.data, &key, 16, b"C2").unwrap();
    let mut bad = c2.clone();
    let n = bad.len();
    bad[n - 3] = if bad[n - 3] == b'A' { b'B' } else { b'A' };
    assert_ne!(bad, c2);
    v1_put(&paths.data, &key, &[(16, b"C2", &bad)]);
    let original = c.four("main");
    // the dry run says so, and counts nothing as quarantined for it
    let p = plan(&paths, "main", &key, &Options::default()).unwrap();
    let r = p.refusals.iter().find(|r| r.starts_with("CUSTOMERS.TAXID: 1 encrypted value(s) do not open")).unwrap_or_else(|| panic!("{:?}", p.refusals));
    assert!(r.contains("C2") && r.contains("never drops a value"), "{}", r);
    // the move is refused, whole, with that reason among its reasons
    match migrate_database(&paths.base, &c.master(), false, &Options::default()) {
        Err(Error::Refused { reasons, .. }) => assert!(reasons.iter().any(|r| r.contains("CUSTOMERS.TAXID") && r.contains("do not open")), "{:?}", reasons),
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert_eq!(c.four("main"), original, "a refused move changes nothing");
    assert!(!exists(&Names::of(&paths).backup) && !exists(&Names::of(&paths).data_new));
    // even where a test makes the move ignore its refusals, the verification does not accept a value that is not
    // sealed in format 2: the move fails, and the format-1 files are as they were
    let opts = Options { ignore_refusals: true, ..Options::default() };
    let e = migrate_database(&paths.base, &c.master(), false, &opts).err().expect("the move fails");
    assert!(e.to_string().contains("cannot be carried") && e.to_string().contains("does not open"), "{}", e);
    assert_eq!(c.four("main"), original);
    assert_eq!(format_of(&paths.data, &key), 1);
}

#[test]
fn the_nfd_record_opens_under_its_nfc_id_and_what_was_left_in_the_clear_is_sealed() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    // the dry run says what it will do to keys, ids and plaintext
    let p = plan(&paths, "main", &c.key("main"), &Options::default()).unwrap();
    let text = p.render();
    assert!(text.contains("CUSTOMERS.TAXID: 3 value(s) sealed again"), "{}", text);
    assert!(text.contains("NOTES.BODY: 0 value(s) sealed again; 1 value(s) were stored in the clear in an encrypted field (e.g. N1) and are sealed now"), "{}", text);
    // (the fixture's "Café" is stored under its NFC id, and its value was sealed under the NFD spelling: the move opens it so)
    assert!(text.contains("bulk records expired ("), "{}", text);
    let (paths, key, db) = moved_main(&c);
    let st = db.catalog().state();
    let cust = &st.files["CUSTOMERS"];
    let nfc = "Caf\u{e9}";
    let stored = store::Reader::get(db.store().as_ref(), cust.row.ks, nfc.as_bytes()).unwrap().expect("found under its NFC id");
    assert!(store::Reader::get(db.store().as_ref(), cust.row.ks, "Cafe\u{301}".as_bytes()).unwrap().is_none(), "no record under the NFD spelling");
    let taxid = catalog::rec::field_slice(&stored, 3);
    assert!(record::enc::is_v2(taxid));
    let crypt = db.crypt();
    let open = |id: &str| record::enc::open_v2(&crypt.field_key(&cust.row.id, cust.row.key_fid(3)), record::enc::Bound { file_id: &cust.row.id, fid: cust.row.key_fid(3) }, id.as_bytes(), taxid);
    assert!(open(nfc).is_ok(), "opens under the NFC id");
    assert!(open("Cafe\u{301}").is_err(), "it is bound to the NFC id, the one the record has");
    // the value that format 1 left in the clear in an encrypted field is sealed, and says what it said
    let notes = &st.files["NOTES"];
    let n1 = store::Reader::get(db.store().as_ref(), notes.row.ks, b"N1").unwrap().unwrap();
    let body = catalog::rec::field_slice(&n1, 1);
    assert!(record::enc::is_v2(body), "{:?}", String::from_utf8_lossy(body));
    assert_eq!(record::enc::open_v2(&crypt.field_key(&notes.row.id, notes.row.key_fid(1)), record::enc::Bound { file_id: &notes.row.id, fid: notes.row.key_fid(1) }, b"N1", body).unwrap(), b"a private note");
    // the ref that named the NFD id names the NFC one now, and the indexes of both files are whole
    let orders = &st.files["ORDERS"];
    let o3 = store::Reader::get(db.store().as_ref(), orders.row.ks, b"O3").unwrap().unwrap();
    assert_eq!(catalog::rec::field_slice(&o3, 1), nfc.as_bytes());
    for f in ["CUSTOMERS", "ORDERS", "NOTES"] {
        assert!(db.catalog().verify_indexes(f).unwrap().is_empty(), "{}: {:?}", f, db.catalog().verify_indexes(f));
    }
    // no value of any encrypted field of the moved file is left in format 1 or in the clear
    for f in ["CUSTOMERS", "NOTES"] {
        let m = &st.files[f];
        for (id, data) in store::Reader::range(db.store().as_ref(), m.row.ks, None, None, store::Direction::Forward, None).unwrap() {
            for &p in &m.row.encrypted {
                let v = catalog::rec::field_slice(&data, p);
                assert!(v.is_empty() || record::enc::is_v2(v), "{} {} field {}", f, String::from_utf8_lossy(&id), p);
            }
        }
    }
    // the move record keeps what the old audit bodies need: the maps, and the number of the last old entry
    let mr = db.move_record().expect("a moved database has its move record");
    assert_eq!(mr.audit_last_v1, db.journals().audit.count() - 2, "the move's own two entries come after it");
    let cf = mr.file_by_v1_ks(16).expect("CUSTOMERS had keyspace 16");
    assert_eq!((cf.id.as_str(), cf.ks, cf.v1_name.as_str()), (cust.row.id.as_str(), cust.row.ks, "CUSTOMERS"));
    assert!(cf.fields.iter().any(|x| x.pos == 3 && x.encrypted && x.fid == 3 && x.key_fid == 3));
    // the old before / after bodies open with the read-only opener: an audit entry of CUSTOMERS from before the move
    let root = crate::field_root(&c.master());
    let old_audit = db.journals().audit.entries(0, 1000).unwrap();
    let mut opened = 0;
    for (seq, e) in old_audit.iter().filter(|(s, e)| *s <= mr.audit_last_v1 && e.file == 16 && e.action == Action::Write) {
        for body in [&e.before, &e.after].into_iter().flatten() {
            let v = catalog::rec::field_slice(body, 3);
            if record::enc::is_v1(v) {
                assert!(mr.open_v1(&root, 16, 3, &e.record_id, v).is_ok(), "entry {} of {}", seq, String::from_utf8_lossy(&e.record_id));
                opened += 1;
            }
        }
    }
    assert!(opened >= 1, "the fixture's history holds a sealed value of CUSTOMERS");
    // a second open writes nothing
    drop(db);
    let (data, archive, audit_file) = (std::fs::read(&paths.data).unwrap(), std::fs::read(&paths.archive).unwrap(), RawFile::open(&paths.audit, &audit::file_key(&key), Access::ReadOnly).unwrap().keyspaces().unwrap());
    drop(Database::open(&paths.base, &c.master()).unwrap());
    assert_eq!(std::fs::read(&paths.data).unwrap(), data);
    assert_eq!(std::fs::read(&paths.archive).unwrap(), archive);
    assert_eq!(RawFile::open(&paths.audit, &audit::file_key(&key), Access::ReadOnly).unwrap().keyspaces().unwrap(), audit_file);
}

#[test]
fn the_ids_of_a_database_and_of_its_files_are_what_a_move_of_a_copy_of_it_gives_again() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    // a restore: the data file kept in `NAME.format1` (copied) is moved by the same transform
    let copy = c.root.join("restore.wmv");
    std::fs::copy(&paths.data, &copy).unwrap();
    let (_, _, db) = moved_main(&c);
    let live_ids: Vec<(String, String)> = db.catalog().state().files.values().map(|m| (m.row.name.clone(), m.row.id.clone())).collect();
    let live_db_id = db.crypt().db_id().to_string();
    let live_values = all_rows(&Paths::of(&c.base("main")).data, &key);
    drop(db);
    // (the copy takes the names and the number of old audit entries from the files the move kept)
    // (the switches the system database held for main: the live move took them from its old rows, still there)
    let held = super::held_for(&c.base("main"), "main", &c.master()).unwrap();
    super::move_copy_held(&copy, &key, false, &Paths::of(&c.base("main.format1").join("main")), Some(&crate::field_root(&c.master())), &held).unwrap();
    let restored = all_rows(&copy, &key);
    // every file/1 record, the database's id, the move record and every sealed value are the same bytes
    for r in live_values.iter().filter(|r| r.ks == ks::FILES || r.ks == ks::DB_ID || r.ks == ks::MOVE_RECORD || r.ks >= ks::FIRST_USER) {
        assert!(restored.contains(r), "keyspace {} {:?} is not in the restore", r.ks, String::from_utf8_lossy(&r.key[..r.key.len().min(30)]));
    }
    let ids: Vec<(String, String)> = live_ids;
    assert_eq!(ids.len(), 3);
    assert!(ids.iter().all(|(_, i)| crate::keys::is_id(i)) && crate::keys::is_id(&live_db_id));
    let mut all: Vec<&String> = ids.iter().map(|(_, i)| i).collect();
    all.push(&live_db_id);
    all.sort();
    all.dedup();
    assert_eq!(all.len(), 4, "the ids differ: the database's and each file's");
}

#[test]
fn a_renamed_database_is_moved_and_restored_from_its_backup_to_what_the_live_one_holds() {
    let Some(c) = Copy::new() else { return };
    // `main` renamed to `moved` (its key file still says `main`, the name its values were sealed under)
    for ext in ["wmv", "key", "audit", "wal-archive"] {
        std::fs::rename(c.base(&format!("main.{}", ext)), c.base(&format!("moved.{}", ext))).unwrap();
    }
    let paths = Paths::of(&c.base("moved"));
    let key = read_key_file(&paths, &c.master()).unwrap();
    let opts = Options { ignore_refusals: true, ..Options::default() };
    match migrate_database(&paths.base, &c.master(), false, &opts).unwrap() {
        Outcome::Moved(_) => {}
        other => panic!("{:?}", other),
    }
    let db = Database::open(&paths.base, &c.master()).unwrap();
    let mr = db.move_record().unwrap();
    assert_eq!(mr.v1_names, vec!["moved".to_string(), "main".to_string()], "the name now, and the one its key file records");
    drop(db);
    // the restore: rebuilt from `moved.format1/` and the live archive, then compared with the live file
    let out = c.root.join("restored.wmv");
    let r = super::restore(&paths.base, &c.base("moved.format1"), &c.master(), &out).unwrap();
    assert!(r.differences.is_empty(), "{:?}", r.differences);
    assert!(r.rows > 0);
    assert_eq!(all_rows(&out, &key), all_rows(&paths.data, &key), "the restored file equals the live one, row for row");
    // and it refuses to overwrite a file
    assert!(matches!(super::restore(&paths.base, &c.base("moved.format1"), &c.master(), &out), Err(Error::Exists(_))));
}

#[test]
fn restore_refuses_what_is_not_the_kept_old_files_and_a_database_that_is_open() {
    let Some(c) = Copy::new() else { return };
    let (paths, _key, db) = moved_main(&c);
    let out = c.root.join("never.wmv");
    // the database is open (its lock is held): refused, with the message every command gives
    let e = super::restore(&paths.base, &c.base("main.format1"), &c.master(), &out).err().expect("refused while open");
    assert!(matches!(e, Error::InUse { .. }), "{}", e);
    assert!(!out.exists());
    drop(db);
    // the live data directory is not the old files (it holds several data files, and the live one)
    let e = super::restore(&paths.base, &c.root.join("data"), &c.master(), &out).err().expect("refused").to_string();
    assert!(e.contains("data file(s)"), "{}", e);
    // a directory with the moved database's own files (storage format 3) is not it either
    let d = c.root.join("copy2");
    std::fs::create_dir_all(&d).unwrap();
    for ext in ["wmv", "key", "audit", "wal-archive"] {
        std::fs::copy(c.base(&format!("main.{}", ext)), d.join(format!("main.{}", ext))).unwrap();
    }
    let e = super::restore(&paths.base, &d, &c.master(), &out).err().expect("refused").to_string();
    assert!(e.contains("storage format 3, not 1 or 2"), "{}", e);
    assert!(!out.exists(), "nothing was made");
}

#[test]
fn positions_that_hold_data_and_no_field_are_taken_as_dropped_and_listed() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    // CUSTOMERS has fields at 1, 2 and 3: a record holds text at position 4 (a field dropped in format 1)
    v1_put(&paths.data, &key, &[(16, b"X9", b"n\x1d\x1d\x1dleft by a dropped field")]);
    let text = plan(&paths, "main", &key, &Options::default()).unwrap().render();
    assert!(text.contains("positions that hold data and have no field (1 file(s))") && text.contains("CUSTOMERS: position(s) 4"), "{}", text);
    let (_, _, db) = moved_main(&c);
    let st = db.catalog().state();
    assert_eq!(st.files["CUSTOMERS"].def.as_ref().unwrap().dropped_pos, vec![4]);
    let op = text::json::parse(r#"{"op":"define_field","file":"CUSTOMERS","name":"NEWFIELD","pos":4,"type":"text"}"#).unwrap();
    let e = db.catalog().apply("tester", "local", &op).unwrap_err().to_string();
    assert!(e.contains("never given twice"), "{}", e);
}

#[test]
fn an_id_that_is_not_text_is_listed_and_refuses_the_move() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    v1_put(&paths.data, &key, &[(16, &[0xff, 0xfe, b'x'], b"x\x1d\x1d")]);
    let p = plan(&paths, "main", &key, &Options::default()).unwrap();
    let r = p.refusals.iter().find(|r| r.starts_with("CUSTOMERS: 1 record id(s) break the id rules")).unwrap_or_else(|| panic!("{:?}", p.refusals));
    assert!(r.contains("not UTF-8"), "{}", r);
}

#[test]
fn an_id_that_is_one_text_with_another_in_nfc_refuses_even_when_the_other_is_ascii() {
    // the Kelvin sign is K once written in NFC
    assert_eq!(text::normalize::nfc("\u{212A}"), "K", "the NFC of the Kelvin sign is the letter K");
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    v1_put(&paths.data, &key, &[(16, "\u{212A}".as_bytes(), b"Kelvin\x1d\x1d"), (16, b"K", b"Kay\x1d\x1d")]);
    let p = plan(&paths, "main", &key, &Options::default()).unwrap();
    assert!(p.refusals.iter().any(|r| r.starts_with("CUSTOMERS: record ids that are the same text once written in NFC") && r.contains("\u{212A}")), "{:?}", p.refusals);
}

#[test]
fn an_id_that_breaks_the_id_rules_is_listed_and_refuses_the_move() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    v1_put(&paths.data, &key, &[(16, b" padded", b"x\x1d\x1d"), (16, b"tab\tid", b"y\x1d\x1d")]);
    let p = plan(&paths, "main", &key, &Options::default()).unwrap();
    let r = p.refusals.iter().find(|r| r.starts_with("CUSTOMERS: 2 record id(s) break the id rules")).unwrap_or_else(|| panic!("{:?}", p.refusals));
    assert!(r.contains("rename-id"), "{}", r);
}

#[test]
fn a_value_that_looks_sealed_where_nothing_is_encrypted_is_counted_and_carried_as_it_is() {
    let Some(c) = Copy::new() else { return };
    let paths = Paths::of(&c.base("main"));
    let key = c.key("main");
    v1_put(&paths.data, &key, &[(16, b"S1", b"Stray\x1d\x01e1:AAAA\x1d")]);
    let p = plan(&paths, "main", &key, &Options::default()).unwrap();
    let text = p.render();
    assert!(text.contains("look sealed at a position that is not encrypted") && text.contains("CUSTOMERS: 1 value(s) (e.g. record S1)"), "{}", text);
}
