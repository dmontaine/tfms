// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `wmv key rotate --after-theft` as the system runs it (rotation step R2b, `cleanroom/shared/key-rotation-names.md` sections 15 and 16): the
//! steps the command line takes are made here in the order the section fixes, and what a thief who holds EVERYTHING of before (the master key,
//! the kit, every database key and root, a copy of the disk) can then read of what was written after: nothing.

use auth::kit::RecoveryRecord;
use auth::rotation::{self, Driven};
use auth::theft::Run;
use auth::{Config, Grant, Level, System};
use crypto::SecretKey;
use db::keyfile;
use db::recovery::{self, Params, Secret};
use std::path::{Path, PathBuf};

fn cfg() -> Config {
    Config { moderate_hash: false, ..Config::default() }
}

fn scratch(tag: &str) -> PathBuf {
    let d = PathBuf::from(format!("/home/don/vs/r2b-sys-{}-{}", tag, std::process::id()));
    let _ = db::backup::make::remove_tree(&d);
    d
}

/// What the person holds of the new kit and what the stolen disk holds of the old.
struct Made {
    new: SecretKey,
    secret: Secret,
    k: SecretKey,
    id: String,
    no: u32,
    params: Params,
}

/// An installation: the system database, a database `main` with ORDERS (CUST, an encrypted indexed SECRET) holding `records`, a person `ann`
/// with a second factor and an API token on `main`, a provider with a key, an OAuth client with a secret, one backup of each (so the kit exists).
fn installation(tag: &str, records: u32) -> (System, PathBuf, SecretKey, String) {
    let dir = scratch(tag);
    let m1 = SecretKey::generate();
    let sys = System::create(&dir, &m1, cfg()).unwrap();
    let main = db::Database::create(&dir.join("main"), &m1).unwrap();
    for op in [
        r#"{"op":"create_file","file":"ORDERS"}"#,
        r#"{"op":"define_field","file":"ORDERS","name":"CUST","pos":1,"type":"text"}"#,
        r#"{"op":"define_field","file":"ORDERS","name":"SECRET","pos":2,"type":"text","encrypted":true}"#,
        r#"{"op":"index","file":"ORDERS","field":"SECRET"}"#,
    ] {
        main.catalog().apply("tester", "local", &text::json::parse(op).unwrap()).unwrap();
    }
    let st = main.catalog().state();
    let row = &st.files["ORDERS"].row;
    for i in 1..=records {
        let id = format!("A{:04}", i);
        let sealed = main.crypt().seal_field_value(&row.id, row.key_fid(2), id.as_bytes(), format!("S-{}", i).as_bytes());
        let data = catalog::rec::set_field(&catalog::rec::set_field(b"", 1, format!("C{}", i).as_bytes()), 2, &sealed);
        main.session().write(row.ks, id.as_bytes(), &data).unwrap();
    }
    drop(main);
    sys.add_user("ann", "Ann", "ann-sign-in-pw-1", false, false, "t").unwrap();
    sys.set_api("ann", true, "t").unwrap();
    sys.set_grant("ann", "main", Some(Grant::new(Level::Developer)), "t").unwrap();
    sys.set_api_enabled("main", true, "t", "local").unwrap();
    sys.set_totp("ann", &System::new_totp_secret(), "t").unwrap();
    sys.ai_put_provider(
        "deepseek",
        auth::ai::ProviderInput { kind: "openai".into(), address: Some("https://api.deepseek.com".into()), model: "deepseek-chat".into(), key: auth::ai::KeyChange::Set("sk-made-up-provider-key-0001".into()), processed: Some("abroad".into()), training: Some("no".into()) },
        "t",
        "local",
    )
    .unwrap();
    let (_, token) = sys.create_token("ann", "main", Level::Developer, &[], "t", journal::audit::now_ms() + 3_600_000, "t", "local").unwrap();
    sys.backup_one("main", "t", "local").unwrap();
    sys.backup_one("system", "t", "local").unwrap();
    (sys, dir, m1, token)
}

fn start_after_theft(sys: &System, dir: &Path, revoke: bool, pause: bool) -> Made {
    let new = SecretKey::generate();
    let to = sys.rotation_next_generation();
    // 1. the new kit, made by the command line itself (K14, D1)
    let (secret, params) = (Secret::generate(), Params::fresh());
    let k = recovery::derive(&secret, &params).unwrap();
    let (id, no) = (recovery::kit_id_text(&k), sys.recovery_next_kit_no());
    let lock = recovery::make_lock(&k, &params, no, &new, to);
    std::fs::write(dir.join("recovery.lock"), &lock).unwrap();
    // 3. the system is told the generation, the id and the kind
    sys.rotation_begin_after_theft(to, &rotation::id_text(&new), (id.clone(), no), revoke, pause, "t", "local").unwrap();
    Made { new, secret, k, id, no, params }
}

/// The restart (the system's `drive`), the kit handed over sealed under the NEW system root, the credential finish, the long phases.
fn finish_after_theft(dir: &Path, sys: System, old: &SecretKey, m: &Made) -> (System, Run) {
    let masters = [old.clone(), m.new.clone()];
    let (sys, _) = match rotation::drive(dir, sys, old.clone(), &masters, &cfg()).unwrap() {
        Driven::Moved(s, k) => (s, k),
        _ => panic!("the restart did not move"),
    };
    assert_eq!(sys.after_theft_active().map(|r| r.state), Some("kit".to_string()), "the system database is done and the rotation waits for the kit");
    // 4. only now: the secret and K sealed under the NEW system root's kit-wrap, handed over
    let kf = keyfile::read_v2(&db::Paths::of(&dir.join("system")), &m.new).unwrap();
    let purpose = db::purpose_key(kf.field_root.key(), &kf.db_id, "kit-wrap");
    let rec = RecoveryRecord { kit_id: m.id.clone(), kit_no: m.no, params: m.params, sealed: recovery::wrap_secret(&purpose, &m.id, &m.secret, &m.k), made_ms: 0, void_ms: None };
    sys.after_theft_kit_handoff(&rec, "file", false, "t", "local").unwrap();
    // 5. (the credential is the command line's) 6. the long phases
    sys.after_theft_credential_done().unwrap();
    let run = sys.after_theft_run("t", "local");
    (sys, run)
}

fn headers(dir: &Path) -> Vec<(String, u32, [u8; 16])> {
    let mut v: Vec<_> = rotation::scan_key_files(dir).into_iter().filter(|k| k.live).map(|k| (k.name, k.gen, k.fp)).collect();
    v.sort();
    v
}

#[test]
fn an_after_theft_leaves_a_thief_who_holds_everything_of_before_nothing_written_after() {
    let (sys, dir, m1, token) = installation("steal", 5);
    // what the thief has: a copy of the disk, the master key, the kit, every key in every key file
    let stolen = scratch("steal-copy");
    copy_tree(&dir, &stolen);
    let old_kit_id = sys.kit_current_id().unwrap();
    let old_kf: Vec<(String, keyfile::KeyFile)> = ["system", "main"].iter().map(|n| (n.to_string(), keyfile::read_v2(&db::Paths::of(&stolen.join(n)), &m1).unwrap())).collect();
    let before_dk: Vec<u32> = old_kf.iter().map(|(_, k)| k.db_key_gen()).collect();
    assert_eq!(before_dk, vec![1, 1]);

    let made = start_after_theft(&sys, &dir, false, false);
    let (sys, run) = finish_after_theft(&dir, sys, &m1, &made);
    assert_eq!(run, Run::Finished);
    assert!(sys.rotation_active().is_none(), "finished");

    // every key file is under the NEW master (generation 2) and the old master opens none
    let h = headers(&dir);
    assert!(h.iter().all(|(_, g, fp)| *g == 2 && *fp == keyfile::fingerprint(&made.new)), "{:?}", h.iter().map(|x| (x.0.clone(), x.1)).collect::<Vec<_>>());
    for n in ["system", "main"] {
        assert!(keyfile::read_v2(&db::Paths::of(&dir.join(n)), &m1).is_err(), "the old master opens no key file of {}", n);
    }
    // every database and the system database are on a new database key and a new field root; the old roots are kept for reading only
    for (n, old) in &old_kf {
        let kf = keyfile::read_v2(&db::Paths::of(&dir.join(n)), &made.new).unwrap();
        assert_eq!((kf.db_key_gen(), kf.field_root_gen()), (2, 2), "{}", n);
        assert!(kf.db_key.kept.is_empty() && kf.db_key.next.is_none() && kf.field_root.next.is_none(), "{}", n);
        assert_eq!(kf.field_root.kept.iter().map(|s| s.gen).collect::<Vec<_>>(), vec![1], "{}", n);
        // the stolen database key opens none of the three files written under the new one
        let paths = db::Paths::of(&dir.join(n));
        assert!(store::SqlStore::open(&paths.data, Some(old.db_key.key())).is_err(), "{}: the old database key opens the data file", n);
        assert!(journal::audit::AuditJournal::open(&paths.audit, old.db_key.key()).is_err(), "{}: the old database key opens the audit", n);
        assert!(journal::archive::Archive::open_read_only(&paths.archive, old.db_key.key()).is_err(), "{}: the old database key opens the archive", n);
        // and the stolen roots do not seal what the database holds now
        assert_ne!(kf.db_key.key().as_bytes(), old.db_key.key().as_bytes());
        assert_ne!(kf.field_root.key().as_bytes(), old.field_root.key().as_bytes());
    }
    // the values of `main` are sealed again: `e3` of generation 2, and the stolen root (as generation 2) does not open one
    let main = sys.open_database("main").unwrap().unwrap();
    let st = main.catalog().state();
    let row = &st.files["ORDERS"].row;
    let ring = main.crypt().field_ring(&row.id, row.key_fid(2));
    let thief = db::Crypt::new(old_kf[1].1.field_root.key().clone(), &old_kf[1].1.db_id);
    let thief_ring = thief.field_ring(&row.id, row.key_fid(2));
    for i in 1..=5u32 {
        let id = format!("A{:04}", i);
        let v = store::Reader::get(main.store().as_ref(), row.ks, id.as_bytes()).unwrap().unwrap();
        let sealed = catalog::rec::field_slice(&v, 2);
        assert!(sealed.starts_with(b"\x01e3:2:"), "{} is e3 of generation 2", id);
        let b = record::enc::Bound { file_id: &row.id, fid: row.key_fid(2) };
        assert_eq!(record::enc::open_value(&ring, b, id.as_bytes(), sealed).unwrap(), format!("S-{}", i).into_bytes());
        assert!(record::enc::open_value(&thief_ring, b, id.as_bytes(), sealed).is_err(), "the stolen root opens {}", id);
    }
    drop(main);
    // the lock: it opens to the new master under the NEW kit only; the old kit's K opens nothing written since
    let lock = std::fs::read(dir.join("recovery.lock")).unwrap();
    assert!(crypto::ct_eq(recovery::open_lock(&lock, &made.k).unwrap().as_bytes(), made.new.as_bytes()));
    let old_lock = std::fs::read(stolen.join("recovery.lock")).unwrap();
    assert_ne!(recovery::read_lock(&lock).unwrap().kit_id_text(), recovery::read_lock(&old_lock).unwrap().kit_id_text());
    assert_eq!(recovery::read_lock(&old_lock).unwrap().kit_id_text(), old_kit_id);
    assert_eq!(sys.kit_current_id().unwrap(), made.id);
    // every backup of the system database and `main` written after the finish carries the new kit's lock
    for e in sys.backup_entries(None).iter().filter(|e| e.state == db::backup::list::State::Verified) {
        assert_eq!(e.manifest.recovery.as_ref().map(|m| m.kit_id.clone()), Some(made.id.clone()), "{} {}", e.db, e.stamp);
    }
    // the older backups need the old kit's paper
    assert!(sys.backup_entries(None).iter().any(|e| matches!(e.state, db::backup::list::State::NeedsKit(1))), "the backups made before need the old kit");
    // the old kit is VOID and the checklist stands
    let retired = sys.retired_json().to_text();
    assert!(retired.contains(&old_kit_id), "{}", retired);
    let codes: Vec<String> = sys.backup_status_json(journal::audit::now_ms()).to_text().split("\"code\":\"").skip(1).map(|s| s.split('"').next().unwrap().to_string()).collect();
    for want in ["after_theft_second_factors", "after_theft_passwords", "after_theft_provider_keys", "after_theft_old_backups"] {
        assert!(codes.iter().any(|c| c == want), "{} is on the health page: {:?}", want, codes);
    }
    // no key of the stolen generation is left in any file of the data directory but the kept roots: no `.next`, `.new`, `.prev`, intent
    let left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".next") || n.ends_with(".new") || n.ends_with(".prev") || n.ends_with(".rotate.intent") || n.ends_with(".partial")).collect();
    assert!(left.is_empty(), "{:?}", left);
    // the older token still signs in (its key is kept), the TOTP secret and the provider key are sealed under the new keys and open
    let t = sys.token_from_text(&token).expect("an older token works after the finish");
    assert_eq!(t.key_gen, 2, "a hit under the older key is hashed again under the key in use");
    assert!(sys.token_from_text(&token).is_some());
    // RN11: a new token carries the new prefix, and the same token with the old prefix (one a person copied before the rename) is still accepted
    assert!(token.starts_with("wmv_"), "{}", token);
    let old_form = format!("tfmd_{}", &token["wmv_".len()..]);
    assert!(sys.token_from_text(&old_form).is_some(), "the old prefix is still accepted");
    let ann = sys.user("ann").unwrap().unwrap();
    assert!(ann.totp.as_deref().unwrap().starts_with("2:"), "the TOTP secret is sealed in the generation-2 form");
    assert!(sys.totp_secret(&ann).is_some());
    assert_eq!(sys.ai_provider_key("deepseek").as_deref(), Some("sk-made-up-provider-key-0001"));
    // nothing names the older token key any more: it is dropped from the key file
    assert_eq!(sys.drop_unused_kept_token_keys().unwrap(), 1);
    let kf = keyfile::read_v2(&db::Paths::of(&dir.join("system")), &made.new).unwrap();
    let s = kf.system.unwrap();
    assert!(s.token.kept.is_empty() && s.totp.kept.is_empty() && s.ai.kept.is_empty(), "no system key of the stolen generation is kept");
    assert_eq!((s.token.gen(), s.totp.gen(), s.ai.gen()), (2, 2, 2));
    let _ = std::fs::remove_dir_all(&stolen);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn revoke_tokens_ends_every_token_secret_and_value_and_the_older_token_key_goes_at_the_finish() {
    let (sys, dir, m1, token) = installation("revoke", 2);
    assert!(sys.token_from_text(&token).is_some());
    let made = start_after_theft(&sys, &dir, true, false);
    let (sys, run) = finish_after_theft(&dir, sys, &m1, &made);
    assert_eq!(run, Run::Finished);
    assert!(sys.token_from_text(&token).is_none(), "every token ended at the start");
    assert!(sys.kept_token_generations().is_empty() || sys.drop_unused_kept_token_keys().unwrap() == 1);
    assert!(sys.tokens().unwrap().iter().all(|t| t.revoked));
    // the second factor and the provider key are NOT ended: they are sealed again under the new keys (the checklist asks for new ones)
    assert!(sys.totp_secret(&sys.user("ann").unwrap().unwrap()).is_some());
    assert!(sys.ai_provider_key("deepseek").is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_new_master_is_never_sealed_under_a_key_of_the_stolen_generation() {
    // D1: the lock the command line wrote opens to the new master under the NEW kit; nothing in the OLD system database's files (its data file,
    // its audit, its archive under the old key) holds the new kit's recovery record
    let (sys, dir, m1, _) = installation("d1", 1);
    let old_sys_kf = keyfile::read_v2(&db::Paths::of(&dir.join("system")), &m1).unwrap();
    let made = start_after_theft(&sys, &dir, false, false);
    let (sys, run) = finish_after_theft(&dir, sys, &m1, &made);
    assert_eq!(run, Run::Finished);
    // the archive the swap closed is under the OLD key: its frames name no recovery record of the new kit
    let closed = db::Paths::of(&dir.join("system")).archive;
    let closed = closed.with_file_name(format!("{}.1", closed.file_name().unwrap().to_string_lossy()));
    assert!(closed.exists(), "the closed archive of the old database key is kept: {}", closed.display());
    let a = journal::archive::Archive::open_read_only(&closed, old_sys_kf.db_key.key()).expect("opens under the old key");
    let wanted = format!("recovery/{}", made.id);
    let (mut frames, mut recovery_puts) = (0, 0);
    for f in a.frames().unwrap() {
        frames += 1;
        if let journal::archive::Kind::Commit(b) = &f.kind {
            for op in &b.ops {
                if let store::Op::Put { key, value, .. } = op {
                    assert!(key != wanted.as_bytes(), "an old-key frame puts {}", wanted);
                    assert!(!value.windows(made.params.salt.len()).any(|w| w == made.params.salt), "an old-key frame holds the new kit's salt");
                    recovery_puts += key.starts_with(b"recovery/") as u32;
                }
            }
        }
    }
    assert!(frames > 0 && recovery_puts > 0, "the old archive holds the OLD kit's records and no other ({} frames)", frames);
    // the new system database holds it (sealed under the NEW root)
    assert!(sys.recovery_current().is_some_and(|r| r.kit_id == made.id));
    let _ = std::fs::remove_dir_all(&dir);
}

/// An OAuth client with a secret, and a refresh token and a code hashed under the token key of generation 1.
fn oauth_values(sys: &System) -> (auth::oauth::Client, String, String) {
    let spec = auth::oauth::ClientSpec { name: "shop-app".into(), secret: true, flows: vec!["code".into()], redirects: vec!["https://app.example.test/cb".into()], dbs: vec!["main".into()], audiences: vec!["api".into()], scopes: vec!["read".into()], ..Default::default() };
    let (client, secret) = sys.oauth_client_add(&spec, "t", "local").unwrap();
    let (refresh, code) = ("wmvr_made-up-refresh-value".to_string(), "made-up-code-value".to_string());
    let rec = |kind: &str| auth::jx::obj(vec![("kind", auth::jx::s(kind)), ("client", auth::jx::s(&client.id)), ("exp", auth::jx::n(journal::audit::now_ms() + 3_600_000))]);
    sys.oauth_put(&format!("{}{}", auth::oauth::REFRESH, sys.oauth_hash(&refresh)), &rec("oauth.refresh/1")).unwrap();
    sys.oauth_put(&format!("{}{}", auth::oauth::CODES, sys.oauth_hash(&code)), &rec("oauth.code/1")).unwrap();
    (client, secret.unwrap(), refresh + "|" + &code)
}

#[test]
fn oauth_values_hashed_under_the_older_token_key_still_work_move_to_the_key_in_use_and_end_with_revoke_tokens() {
    for revoke in [false, true] {
        let (sys, dir, m1, _) = installation(if revoke { "oauth-revoke" } else { "oauth" }, 1);
        let (client, secret, both) = oauth_values(&sys);
        let (refresh, code) = both.split_once('|').unwrap();
        assert!(sys.oauth_client_secret_ok(&client, &secret));
        let made = start_after_theft(&sys, &dir, revoke, false);
        let (sys, run) = finish_after_theft(&dir, sys, &m1, &made);
        assert_eq!(run, Run::Finished);
        let client = sys.oauth_client(&client.id).unwrap().unwrap();
        let (rkey, ckey) = (sys.oauth_key_for(auth::oauth::REFRESH, refresh), sys.oauth_key_for(auth::oauth::CODES, code));
        if revoke {
            assert!(!sys.oauth_client_secret_ok(&client, &secret), "the client's secret ended");
            assert!(sys.oauth_get(&rkey).unwrap().is_none() && sys.oauth_get(&ckey).unwrap().is_none(), "the refresh token and the code ended");
            assert!(sys.kept_token_generations().is_empty(), "nothing names the older token key: it went at the finish");
        } else {
            assert!(sys.oauth_client_secret_ok(&client, &secret), "the secret works under the older token key");
            assert_eq!(sys.oauth_client(&client.id).unwrap().unwrap().secret_gen, 2, "and a hit hashes it again under the key in use");
            for key in [&rkey, &ckey] {
                let rec = sys.oauth_get(key).unwrap().expect("found, moved to the key in use");
                assert_eq!(auth::jx::Get::num(&rec, "key_gen"), Some(2), "{}", key);
            }
            assert_eq!(rkey, format!("{}{}", auth::oauth::REFRESH, sys.oauth_hash(refresh)));
            // nothing names the older token key now (the token was never presented here, so it still does: it ends when its time does)
            assert!(!sys.named_token_generations().unwrap().contains(&1) || sys.kept_token_generations() == vec![1]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

fn health_codes(sys: &System) -> Vec<String> {
    sys.backup_status_json(journal::audit::now_ms()).to_text().split("\"code\":\"").skip(1).map(|s| s.split('"').next().unwrap().to_string()).collect()
}

#[test]
fn the_checklist_is_cleared_by_wmv_seeing_each_item_done_and_by_nothing_else() {
    let (sys, dir, m1, _) = installation("checklist", 2);
    let made = start_after_theft(&sys, &dir, false, false);
    let (sys, run) = finish_after_theft(&dir, sys, &m1, &made);
    assert_eq!(run, Run::Finished);
    let theft = |c: &Vec<String>| c.iter().filter(|c| c.starts_with("after_theft_")).cloned().collect::<Vec<_>>();
    let words = ["kit", "open", "drill", "fail", "paus", "quiet", "restor", "offsite", "same_disk", "copy"];
    let health = sys.backup_status_json(journal::audit::now_ms()).to_text();
    assert_eq!(theft(&health_codes(&sys)).len(), 4, "{:?}", health_codes(&sys));
    // the words of row 65: none of the entries' code, detail or remedy holds one of the words other checks look for
    for h in health.split("{\"code\":\"after_theft").skip(1) {
        let entry = h.split('}').next().unwrap().to_ascii_lowercase();
        for w in words {
            assert!(!entry.contains(w), "{} in {}", w, entry);
        }
    }
    // no verb marks an item: what is done is what WebMV sees - a second factor made again, a password the person chose, a provider key replaced
    sys.set_totp("ann", &System::new_totp_secret(), "ann").unwrap();
    assert!(!health_codes(&sys).contains(&"after_theft_second_factors".to_string()));
    sys.set_password("ann", "a-new-password-of-mine-1", true, "t").unwrap();
    assert!(health_codes(&sys).contains(&"after_theft_passwords".to_string()), "a temporary password the person must change still waits");
    sys.set_password("ann", "a-new-password-of-mine-2", false, "ann").unwrap();
    assert!(!health_codes(&sys).contains(&"after_theft_passwords".to_string()));
    sys.ai_put_provider(
        "deepseek",
        auth::ai::ProviderInput { kind: "openai".into(), address: Some("https://api.deepseek.com".into()), model: "deepseek-chat".into(), key: auth::ai::KeyChange::Set("sk-another-made-up-key-0002".into()), processed: None, training: None },
        "t",
        "local",
    )
    .unwrap();
    assert!(!health_codes(&sys).contains(&"after_theft_provider_keys".to_string()));
    assert_eq!(sys.ai_provider_key("deepseek").as_deref(), Some("sk-another-made-up-key-0002"));
    // the old backups and the closed archives: removed by `backup prune --retired`, then the entry ends
    assert!(health_codes(&sys).contains(&"after_theft_old_backups".to_string()));
    for name in ["main", "system"] {
        sys.backup_prune_retired(name, false, "t", "local").unwrap();
    }
    assert!(theft(&health_codes(&sys)).is_empty(), "{:?}", health_codes(&sys));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_pause_stops_between_databases_a_restore_is_refused_meanwhile_and_resume_goes_on() {
    let (sys, dir, m1, _) = installation("pause", 3);
    let made = start_after_theft(&sys, &dir, false, true);
    // (the record says it waits from the start)
    assert!(sys.rotation_active().is_some_and(|r| r.paused));
    let masters = [m1.clone(), made.new.clone()];
    // while the system database is being done and the kit is not handed over, a backup is `backup.busy`
    assert!(sys.backup_one("main", "t", "local").is_err_and(|e| e.message.contains("rotation")));
    let sys = match rotation::drive(&dir, sys, m1.clone(), &masters, &cfg()).unwrap() {
        Driven::Moved(s, _) => s,
        _ => panic!("no restart"),
    };
    assert!(sys.backup_one("main", "t", "local").is_err(), "no backup before the new kit is in the system database (D1)");
    let kf = keyfile::read_v2(&db::Paths::of(&dir.join("system")), &made.new).unwrap();
    let purpose = db::purpose_key(kf.field_root.key(), &kf.db_id, "kit-wrap");
    let rec = RecoveryRecord { kit_id: made.id.clone(), kit_no: made.no, params: made.params, sealed: recovery::wrap_secret(&purpose, &made.id, &made.secret, &made.k), made_ms: 0, void_ms: None };
    // a kit that is not the rotation's, and one that was sealed under another root, are refused
    let mut wrong = rec.clone();
    wrong.kit_id = "00000000".into();
    assert!(sys.after_theft_kit_handoff(&wrong, "file", false, "t", "local").is_err());
    let mut unsealed = rec.clone();
    unsealed.sealed = recovery::wrap_secret(&purpose, "FFFFFFFF", &made.secret, &made.k);
    assert!(sys.after_theft_kit_handoff(&unsealed, "file", false, "t", "local").is_err());
    // the credential is not finished before the kit is handed over
    assert!(sys.after_theft_credential_done().is_err());
    sys.after_theft_kit_handoff(&rec, "file", false, "t", "local").unwrap();
    sys.after_theft_credential_done().unwrap();
    assert_eq!(sys.after_theft_run("t", "local"), Run::Paused, "it stops at the first database boundary");
    let r = sys.rotation_active().unwrap();
    assert_eq!(r.state, "files");
    assert_eq!(sys.after_theft_phase(&r, "main").0, "wrapped", "main has not been touched");
    // a restore is refused while it runs (waiting included), and a rekey is
    let req = auth::restores::RestoreRequest { db: "main", target: auth::restores::TargetText::Latest, as_name: None, from: None };
    assert!(sys.restore_prepare(&req, "t", "local").is_err_and(|e| format!("{:?}", e).contains("rotation after a theft")));
    assert!(sys.rekey_database("main", "t", "local").is_err());
    // `--pause` again is refused, `--resume` goes on to the end
    assert!(sys.after_theft_set_paused(true, "t", "local").is_err());
    sys.after_theft_set_paused(false, "t", "local").unwrap();
    assert!(sys.after_theft_set_paused(false, "t", "local").is_err(), "nothing waits");
    assert_eq!(sys.after_theft_run("t", "local"), Run::Finished);
    assert!(sys.rotation_active().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The codes of the system audit's key events, in order, read from the journal (what `GET /system/audit` lists).
fn key_event_codes(sys: &System) -> Vec<String> {
    let mut out = Vec::new();
    for (_, e) in sys.journals().audit.entries(0, 100_000).unwrap() {
        let Some(body) = e.after.as_deref().and_then(|b| std::str::from_utf8(b).ok()) else { continue };
        for code in ["key.rotate_waiting", "key.rotate_continued"] {
            if body.contains(&format!("\"code\":\"{}\"", code)) {
                out.push(code.to_string());
            }
        }
    }
    out
}

#[test]
fn each_wait_and_each_resume_of_an_after_theft_is_in_the_system_audit() {
    // row 70 (s16 item 1): `key.rotate_waiting` when the rotation really stops (at a boundary), once per stop; `key.rotate_continued`
    // for each `--resume` that goes on.  A request to wait is not a wait.
    let (sys, dir, m1, _) = installation("auditrows", 3);
    let made = start_after_theft(&sys, &dir, false, true);
    let masters = [m1.clone(), made.new.clone()];
    let sys = match rotation::drive(&dir, sys, m1.clone(), &masters, &cfg()).unwrap() {
        Driven::Moved(s, _) => s,
        _ => panic!("no restart"),
    };
    let kf = keyfile::read_v2(&db::Paths::of(&dir.join("system")), &made.new).unwrap();
    let purpose = db::purpose_key(kf.field_root.key(), &kf.db_id, "kit-wrap");
    let rec = RecoveryRecord { kit_id: made.id.clone(), kit_no: made.no, params: made.params, sealed: recovery::wrap_secret(&purpose, &made.id, &made.secret, &made.k), made_ms: 0, void_ms: None };
    sys.after_theft_kit_handoff(&rec, "file", false, "t", "local").unwrap();
    sys.after_theft_credential_done().unwrap();
    assert!(key_event_codes(&sys).is_empty(), "nothing waited yet");
    // `--after-theft --pause`: it stops at the first boundary - and says so, once however many times the runner meets the wait
    assert_eq!(sys.after_theft_run("t", "local"), Run::Paused);
    assert_eq!(sys.after_theft_run("t", "local"), Run::Paused);
    assert_eq!(key_event_codes(&sys), ["key.rotate_waiting"]);
    // `--resume`
    sys.after_theft_set_paused(false, "t", "local").unwrap();
    assert_eq!(key_event_codes(&sys), ["key.rotate_waiting", "key.rotate_continued"]);
    // `--pause` alone while it runs is only a request: the row comes when the engine stops at its next boundary
    sys.after_theft_set_paused(true, "t", "local").unwrap();
    assert_eq!(key_event_codes(&sys), ["key.rotate_waiting", "key.rotate_continued"], "a request is not yet a wait");
    assert_eq!(sys.after_theft_run("t", "local"), Run::Paused);
    assert_eq!(key_event_codes(&sys), ["key.rotate_waiting", "key.rotate_continued", "key.rotate_waiting"]);
    sys.after_theft_set_paused(false, "t", "local").unwrap();
    assert_eq!(sys.after_theft_run("t", "local"), Run::Finished);
    assert_eq!(key_event_codes(&sys), ["key.rotate_waiting", "key.rotate_continued", "key.rotate_waiting", "key.rotate_continued"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_refusals_name_every_reason_for_every_database_and_a_waiting_rekey_is_finished_first() {
    let (sys, dir, _, _) = installation("refuse", 2);
    assert!(sys.after_theft_refusal(None, "t", "local").is_none());
    // a prepared restore copy and a storage move's old files, each named
    std::fs::create_dir_all(dir.join("main.prepared")).unwrap();
    std::fs::create_dir_all(dir.join("main.format1")).unwrap();
    let m = sys.after_theft_refusal(None, "t", "local").unwrap();
    assert!(m.contains("main.prepared") && m.contains("main.format1"), "{}", m);
    std::fs::remove_dir_all(dir.join("main.prepared")).unwrap();
    std::fs::remove_dir_all(dir.join("main.format1")).unwrap();
    // too little space is named in bytes
    let m = sys.after_theft_refusal(Some(1000), "t", "local").unwrap();
    assert!(m.contains("1000 are free") && m.contains("bytes"), "{}", m);
    // a rekey that stopped part way is finished forward first, never adopted: nothing then refuses
    let stopped = sys.rekey_database_stopping("main", "t", "local", "values");
    assert!(stopped.is_err());
    assert!(sys.rekey_active().is_some());
    assert!(sys.after_theft_refusal(None, "t", "local").is_none(), "the rekey was finished forward");
    assert!(sys.rekey_active().is_none());
    assert_eq!(sys.generations_of("main").1, 2);
    // a rotation that runs refuses another
    let made = start_after_theft(&sys, &dir, false, false);
    let _ = made;
    assert!(sys.after_theft_refusal(None, "t", "local").is_some_and(|m| m.contains("rotation")));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- R2b fix 1 ------------------------------------------------------------------------------------------------------------------------

#[test]
fn a_database_made_while_the_rotation_waits_is_made_under_the_new_master_and_is_finished_with_the_rest() {
    // item A (N31): created under the new master with generation numbers current; the finish does not say `finished` while a key file names the old master
    let (sys, dir, m1, _) = installation("created", 2);
    let made = start_after_theft(&sys, &dir, false, true);
    let masters = [m1.clone(), made.new.clone()];
    let sys = match rotation::drive(&dir, sys, m1.clone(), &masters, &cfg()).unwrap() {
        Driven::Moved(s, _) => s,
        _ => panic!("no restart"),
    };
    let kf = keyfile::read_v2(&db::Paths::of(&dir.join("system")), &made.new).unwrap();
    let purpose = db::purpose_key(kf.field_root.key(), &kf.db_id, "kit-wrap");
    let rec = RecoveryRecord { kit_id: made.id.clone(), kit_no: made.no, params: made.params, sealed: recovery::wrap_secret(&purpose, &made.id, &made.secret, &made.k), made_ms: 0, void_ms: None };
    sys.after_theft_kit_handoff(&rec, "file", false, "t", "local").unwrap();
    sys.after_theft_credential_done().unwrap();
    assert_eq!(sys.after_theft_run("t", "local"), Run::Paused);
    // `wmv db create mid`, as the command line does it: under the master in use, carrying its number (what the system database's key file says)
    let gen = keyfile::header_of(&std::fs::read(db::Paths::of(&dir.join("system")).key).unwrap()).unwrap().1;
    assert_eq!(gen, 2);
    drop(db::Database::create_at(&dir.join("mid"), &made.new, gen).unwrap());
    let h = keyfile::header_of(&std::fs::read(db::Paths::of(&dir.join("mid")).key).unwrap()).unwrap();
    assert_eq!((h.1, h.2), (2, keyfile::fingerprint(&made.new)), "made under the new master with its number");
    sys.after_theft_set_paused(false, "t", "local").unwrap();
    assert_eq!(sys.after_theft_run("t", "local"), Run::Finished);
    // every key file names the new master and mid is rekeyed with the others
    let h = headers(&dir);
    assert_eq!(h.len(), 3, "{:?}", h);
    assert!(h.iter().all(|(_, g, fp)| *g == 2 && *fp == keyfile::fingerprint(&made.new)), "{:?}", h.iter().map(|x| (x.0.clone(), x.1)).collect::<Vec<_>>());
    let kf = keyfile::read_v2(&db::Paths::of(&dir.join("mid")), &made.new).unwrap();
    assert_eq!((kf.master_gen, kf.db_key_gen(), kf.field_root_gen()), (2, 2, 2));
    assert!(sys.rotations().last().unwrap().databases.contains(&"mid".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_database_made_under_the_old_master_is_never_said_to_be_finished() {
    // the finish's scan: a key file that names the old master (here planted: a copy of main's, which the pass has re-sealed) stops `finished`
    let (sys, dir, m1, _) = installation("stray", 1);
    let stray = dir.join("stray");
    std::fs::create_dir_all(&stray).unwrap();
    let made = start_after_theft(&sys, &dir, false, false);
    let (sys, run) = {
        let masters = [m1.clone(), made.new.clone()];
        let (sys, _) = match rotation::drive(&dir, sys, m1.clone(), &masters, &cfg()).unwrap() {
            Driven::Moved(s, k) => (s, k),
            _ => panic!("no restart"),
        };
        let kf = keyfile::read_v2(&db::Paths::of(&dir.join("system")), &made.new).unwrap();
        let purpose = db::purpose_key(kf.field_root.key(), &kf.db_id, "kit-wrap");
        let rec = RecoveryRecord { kit_id: made.id.clone(), kit_no: made.no, params: made.params, sealed: recovery::wrap_secret(&purpose, &made.id, &made.secret, &made.k), made_ms: 0, void_ms: None };
        sys.after_theft_kit_handoff(&rec, "file", false, "t", "local").unwrap();
        sys.after_theft_credential_done().unwrap();
        // a key file sealed under the OLD master appears in a folder the scan walks
        let old_kf = keyfile::KeyFile::create_at("stray", &m1, &"cd".repeat(16), false, 1);
        keyfile::write_new(&db::Paths::of(&stray.join("stray")), &m1, &old_kf).unwrap();
        let run = sys.after_theft_run("t", "local");
        (sys, run)
    };
    match run {
        Run::Waiting(m) => assert!(m.contains("stray.key") && m.contains("before the theft"), "{}", m),
        other => panic!("{:?}", other),
    }
    assert!(sys.rotation_active().is_some_and(|r| r.state == "verifying"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_setting_and_the_helper_of_a_database_survive_an_after_theft() {
    // item E: a rotation changes no setting
    for revoke in [false, true] {
        let (sys, dir, m1, _) = installation(if revoke { "settings-r" } else { "settings" }, 2);
        sys.ai_put_provider("here", auth::ai::ProviderInput { kind: "ollama".into(), address: Some("http://127.0.0.1:11434".into()), model: "llama3".into(), key: auth::ai::KeyChange::Keep, processed: Some("on this machine".into()), training: Some("none".into()) }, "t", "local").unwrap();
        sys.ai_patch_db("main", Some(true), Some(Some("here".into())), None, "t", "local").unwrap();
        sys.set_ai("ann", true, "t").unwrap();
        sys.set_system_setting("elevate_window_seconds", "300", "t", "local").unwrap();
        sys.set_db_setting("main", "apps_enabled", "on", "t", "local").unwrap();
        let before = (sys.ai_db("main"), sys.api_enabled("main"), sys.apps_enabled("main"), sys.system_num("elevate_window_seconds"), sys.user("ann").unwrap().unwrap().ai);
        assert!(before.0.enabled && before.1 && before.2 && before.3 == 300 && before.4);
        let made = start_after_theft(&sys, &dir, revoke, false);
        let (sys, run) = finish_after_theft(&dir, sys, &m1, &made);
        assert_eq!(run, Run::Finished);
        let after = (sys.ai_db("main"), sys.api_enabled("main"), sys.apps_enabled("main"), sys.system_num("elevate_window_seconds"), sys.user("ann").unwrap().unwrap().ai);
        assert_eq!(before, after, "revoke {}", revoke);
        assert!(sys.ai_provider("here").is_some() && sys.ai_provider("deepseek").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Every `(keyspace, key)` of the database at `base` opened with `master` (read only).
fn rows_of(base: &Path, master: &SecretKey) -> std::collections::BTreeSet<(String, Vec<u8>)> {
    use store::Reader;
    let d = db::Database::open(base, master).unwrap();
    let mut v = std::collections::BTreeSet::new();
    for info in store::ks::ALL {
        for (k, _) in d.store().range(info.ks, None, None, store::Direction::Forward, None).unwrap_or_default() {
            v.insert((info.name.to_string(), k));
        }
    }
    v
}

#[test]
fn no_record_of_the_system_database_or_of_a_database_is_lost_by_an_after_theft() {
    // item E: the system database's phases 1 and 2 (and every database's) keep every row they find
    let (sys, dir, m1, _) = installation("rows", 3);
    sys.ai_put_provider("here", auth::ai::ProviderInput { kind: "ollama".into(), address: Some("http://127.0.0.1:11434".into()), model: "llama3".into(), key: auth::ai::KeyChange::Keep, processed: Some("on this machine".into()), training: Some("none".into()) }, "t", "local").unwrap();
    sys.ai_patch_db("main", Some(true), Some(Some("here".into())), None, "t", "local").unwrap();
    sys.set_ai("ann", true, "t").unwrap();
    sys.set_system_setting("elevate_window_seconds", "300", "t", "local").unwrap();
    sys.set_db_setting("main", "apps_enabled", "on", "t", "local").unwrap();
    sys.oauth_client_add(&auth::oauth::ClientSpec { name: "shop-app".into(), secret: true, flows: vec!["code".into()], redirects: vec!["https://app.example.test/cb".into()], dbs: vec!["main".into()], audiences: vec!["api".into()], scopes: vec!["read".into()], ..Default::default() }, "t", "local").unwrap();
    drop(sys);
    let before: Vec<_> = ["system", "main"].iter().map(|n| rows_of(&dir.join(n), &m1)).collect();
    let sys = System::open(&dir, &m1, cfg()).unwrap();
    let made = start_after_theft(&sys, &dir, false, false);
    let (sys, run) = finish_after_theft(&dir, sys, &m1, &made);
    assert_eq!(run, Run::Finished);
    drop(sys);
    for (i, n) in ["system", "main"].iter().enumerate() {
        let after = rows_of(&dir.join(n), &made.new);
        let lost: Vec<_> = before[i].difference(&after).map(|(k, key)| format!("{} {}", k, String::from_utf8_lossy(key))).collect();
        assert!(lost.is_empty(), "{}: rows lost: {:?}", n, lost);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prune_retired_removes_the_folder_a_restore_kept_when_its_database_key_was_changed_and_counts_it() {
    // item D (s16 item 5): `NAME.before-restore-STAMP` is re-sealed under the new master like every key file, its database key is the stolen
    // one, so it is counted by `after_theft_old_backups` and removed by `backup prune --retired` - and a folder under the CURRENT key is not
    let (sys, dir, m1, _) = installation("kept", 2);
    let kept = dir.join("main.before-restore-20261126-030000");
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::copy(db::Paths::of(&dir.join("main")).key, kept.join("main.key")).unwrap();
    let made = start_after_theft(&sys, &dir, false, false);
    let (sys, run) = finish_after_theft(&dir, sys, &m1, &made);
    assert_eq!(run, Run::Finished);
    // the folder's key file was re-sealed under the new master (it opens) and holds the old database key
    let old = keyfile::read_v2(&db::Paths::of(&kept.join("main")), &made.new).expect("re-sealed under the new master");
    let live = keyfile::read_v2(&db::Paths::of(&dir.join("main")), &made.new).unwrap();
    assert_eq!(old.db_id, live.db_id);
    assert_ne!(old.db_key.key().as_bytes(), live.db_key.key().as_bytes());
    let (before, _, _) = sys.after_theft_old_counts();
    let dry = sys.backup_prune_retired("main", true, "t", "local").unwrap();
    assert!(dry.removed.iter().any(|r| r.folder == "main.before-restore-20261126-030000"), "{:?}", dry.removed);
    assert!(kept.exists(), "a dry run removes nothing");
    let rep = sys.backup_prune_retired("main", false, "t", "local").unwrap();
    assert!(rep.removed.iter().any(|r| r.folder == "main.before-restore-20261126-030000"), "{:?}", rep.removed);
    assert!(!kept.exists(), "the folder was removed");
    let (after, _, _) = sys.after_theft_old_counts();
    assert!(after < before, "{} then {}", before, after);
    // a folder a restore kept AFTER the finish holds the current key: it is not retired
    let kept2 = dir.join("main.before-restore-20261201-030000");
    std::fs::create_dir_all(&kept2).unwrap();
    std::fs::copy(db::Paths::of(&dir.join("main")).key, kept2.join("main.key")).unwrap();
    let rep = sys.backup_prune_retired("main", false, "t", "local").unwrap();
    assert!(rep.removed.iter().all(|r| !r.folder.contains("before-restore")), "{:?}", rep.removed);
    assert!(kept2.exists());
    let _ = db::backup::make::remove_tree(&dir);
}

#[test]
fn a_second_factor_made_before_still_signs_in_after_the_finish_with_and_without_revoke_tokens() {
    // item F: `--revoke-tokens` ends tokens and sessions, not the second factor itself
    for revoke in [false, true] {
        let (sys, dir, m1, _) = installation(if revoke { "totp-r" } else { "totp" }, 1);
        let secret = System::new_totp_secret();
        sys.set_totp("ann", &secret, "t").unwrap();
        let made = start_after_theft(&sys, &dir, revoke, false);
        let (sys, run) = finish_after_theft(&dir, sys, &m1, &made);
        assert_eq!(run, Run::Finished);
        let u = sys.authenticate("ann", "ann-sign-in-pw-1", "127.0.0.1").expect("the password still signs in");
        let now_s = journal::audit::now_ms() / 1000;
        let code = format!("{:06}", auth::totp::totp(&secret, now_s, 6));
        sys.check_second_factor(&u, &code, "127.0.0.1").unwrap_or_else(|e| panic!("revoke {}: the code of the second factor made before is refused: {:?}", revoke, e));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn the_backups_that_end_the_rotation_wait_for_a_backup_of_the_same_database_that_is_running() {
    // R2b fix 3 item 1: another backup (its lock) of `main` is held while the rotation runs; it waits, then finishes
    let (sys, dir, m1, _) = installation("waitbk", 2);
    // a wait that is not long enough ends with the Busy answer (the message of the stop), nothing waits for ever
    {
        let held = db::backup::lock(&sys.backups_root(), "main").unwrap();
        let t0 = std::time::Instant::now();
        let r = sys.backup_many_waiting(&["main".to_string()], "t", "local", std::time::Duration::from_millis(300));
        assert!(r[0].1.as_ref().is_err_and(|e| e.kind == db::backup::Kind::Busy), "{:?}", r[0].1.as_ref().err());
        assert!(t0.elapsed() >= std::time::Duration::from_millis(300));
        drop(held);
        let r = sys.backup_many_waiting(&["main".to_string()], "t", "local", std::time::Duration::from_millis(300));
        assert!(r[0].1.is_ok());
    }
    let made = start_after_theft(&sys, &dir, false, false);
    let held = db::backup::lock(&sys.backups_root(), "main").unwrap();
    let holder = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(2500));
        drop(held);
    });
    let t0 = std::time::Instant::now();
    let (sys, run) = finish_after_theft(&dir, sys, &m1, &made);
    holder.join().unwrap();
    assert_eq!(run, Run::Finished, "the rotation waited for the running backup and finished");
    assert!(t0.elapsed() >= std::time::Duration::from_millis(2000), "it really waited: {:?}", t0.elapsed());
    assert!(sys.rotation_active().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

fn copy_tree(src: &Path, dst: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dst).unwrap();
    std::fs::set_permissions(dst, std::fs::Permissions::from_mode(0o700)).unwrap();
    for e in std::fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let to = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), &to).unwrap();
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
}
