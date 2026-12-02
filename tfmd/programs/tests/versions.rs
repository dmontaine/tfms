// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Deployment versions (studio API section 1): a deploy is a CANDIDATE, one version is LIVE and
//! every run uses it, promotion is atomic, rollback is promoting an older kept version, the live
//! version and the last N are kept, and the layout before candidates becomes version 1, live.

use basic_vm::{Config, ExecRequest, ExecResult, Executor, Outcome, SharedBuffer, Vm};
use crypto::SecretKey;
use programs::deploy::{list_versions, read_meta, read_sources, read_version, stored_version, DeployError, ProjectFile, PromoteError, Registry};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use store::Batch;

static N: AtomicU32 = AtomicU32::new(0);

struct Tmp {
    dir: PathBuf,
    db: Arc<db::Database>,
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn mkdb() -> Tmp {
    let dir = PathBuf::from(format!("/tmp/tfmd-ver-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = db::Database::create(&dir.join("main"), &SecretKey::generate()).unwrap();
    Tmp { dir, db: Arc::new(db) }
}

fn candidate(reg: &Registry, db: &db::Database, bundle: &[(&str, &str)], files: Vec<ProjectFile>, frozen: Option<&str>) -> Result<u64, DeployError> {
    let b: Vec<(String, String)> = bundle.iter().map(|(n, s)| (n.to_string(), s.to_string())).collect();
    let prep = Registry::prepare(&b)?;
    reg.store_candidate(db, prep, files, frozen.map(str::to_string), "tester", "local", 0).map(|d| d.loaded.version)
}

fn promote(reg: &Registry, db: &db::Database, v: u64) -> Result<u64, PromoteError> {
    reg.promote(db, v, "tester", "local", 0, &|_| Ok(())).map(|p| p.from)
}

const GREET1: &str = "subroutine greet(who)\n   print 'one ':who\n   return\nend\n";
const GREET2: &str = "subroutine greet(who)\n   print 'two ':who\n   return\nend\n";
const GREET3: &str = "subroutine greet(who)\n   print 'three ':who\n   return\nend\n";

fn run_greet(l: &programs::deploy::Loaded) -> String {
    let mut vm = Vm::new(Config::default(), l.deployment.clone(), l.deployment.get("greet").unwrap(), vec!["z".into()]);
    let out = SharedBuffer::new();
    vm.set_output(Box::new(out.clone()));
    assert_eq!(vm.run().unwrap(), Outcome::Finished);
    out.text()
}

#[test]
fn a_deploy_is_a_candidate_and_nothing_runs_it_until_it_is_promoted() {
    let t = mkdb();
    let reg = Registry::new(t.db.catalog().scope);
    // nothing is live in a new database
    assert_eq!(reg.current(&t.db, 0).unwrap().version, 0);
    assert_eq!(candidate(&reg, &t.db, &[("greet", GREET1)], vec![], None).unwrap(), 1);
    assert_eq!(stored_version(t.db.store().as_ref()).unwrap(), 0, "a candidate is not live");
    assert_eq!(reg.current(&t.db, 0).unwrap().version, 0);
    assert!(reg.current(&t.db, 0).unwrap().infos.is_empty());
    // the candidate can be loaded and run as a preview, without being live
    let preview = reg.load_version(&t.db, 1, 0).unwrap();
    assert_eq!(run_greet(&preview), "one z\n");
    assert_eq!(reg.current(&t.db, 0).unwrap().version, 0, "a preview does not make it live");
    // promote: now it is the live version, for every registry (another process, after a restart)
    assert_eq!(promote(&reg, &t.db, 1).unwrap(), 0);
    assert_eq!(reg.current(&t.db, 0).unwrap().version, 1);
    assert_eq!(Registry::new(t.db.catalog().scope).current(&t.db, 0).unwrap().version, 1);
    // a second deploy is a candidate again: live is still 1
    assert_eq!(candidate(&reg, &t.db, &[("greet", GREET2)], vec![], None).unwrap(), 2);
    assert_eq!(reg.current(&t.db, 0).unwrap().version, 1);
    let (meta, versions) = reg.versions(&t.db).unwrap();
    assert_eq!((meta.live, meta.latest), (1, 2));
    assert_eq!(versions.iter().map(|v| (v.version, v.promoted_at.is_some())).collect::<Vec<_>>(), vec![(2, false), (1, true)]);
    // refusals: the live one again, one that was never made
    assert!(matches!(promote(&reg, &t.db, 1), Err(PromoteError::AlreadyLive(1))));
    assert!(matches!(promote(&reg, &t.db, 9), Err(PromoteError::NotFound(_))));
    // a bad bundle stores nothing, not even a version number
    assert!(candidate(&reg, &t.db, &[("greet", "print nothing.assigned\n")], vec![], None).is_err());
    assert_eq!(reg.versions(&t.db).unwrap().0.latest, 2);
}

/// EXECUTE, in this test, promotes: the program is then half way through its run.
struct Promoter {
    reg: Arc<Registry>,
    db: Arc<db::Database>,
}

impl Executor for Promoter {
    fn execute(&mut self, _req: &ExecRequest) -> Result<ExecResult, String> {
        promote(&self.reg, &self.db, 2).map(|_| ExecResult::default()).map_err(|e| e.to_string())
    }
}

const MAIN: &str = "call greet('a')\nexecute 'PROMOTE'\ncall greet('b')\n";

#[test]
fn promotion_is_atomic_a_run_that_began_before_it_finishes_on_the_old_version() {
    let t = mkdb();
    let reg = Arc::new(Registry::new(t.db.catalog().scope));
    candidate(&reg, &t.db, &[("greet", GREET1), ("main", MAIN)], vec![], None).unwrap();
    candidate(&reg, &t.db, &[("greet", GREET2), ("main", MAIN)], vec![], None).unwrap();
    promote(&reg, &t.db, 1).unwrap();
    let loaded = reg.current(&t.db, 0).unwrap();
    let mut vm = Vm::new(Config::default(), loaded.deployment.clone(), loaded.deployment.get("main").unwrap(), Vec::new());
    let out = SharedBuffer::new();
    vm.set_output(Box::new(out.clone()));
    vm.set_executor(Box::new(Promoter { reg: reg.clone(), db: t.db.clone() }));
    assert_eq!(vm.run().unwrap(), Outcome::Finished);
    assert_eq!(out.text(), "one a\none b\n", "both CALLs resolve against the version the run began with");
    assert_eq!(stored_version(t.db.store().as_ref()).unwrap(), 2, "the promotion in the middle did happen");
    // a run that begins now has the whole of the new version
    assert_eq!(run_greet(&reg.current(&t.db, 0).unwrap()), "two z\n");
    // one stored pointer decided it: the live number and the sources read together are one version
    let (v, s) = read_sources(t.db.store().as_ref()).unwrap();
    assert_eq!((v, s["greet"].as_str()), (2, GREET2));
}

#[test]
fn rollback_is_promoting_an_older_kept_version() {
    let t = mkdb();
    let reg = Registry::new(t.db.catalog().scope);
    for g in [GREET1, GREET2, GREET3] {
        let v = candidate(&reg, &t.db, &[("greet", g)], vec![], None).unwrap();
        promote(&reg, &t.db, v).unwrap();
    }
    assert_eq!(run_greet(&reg.current(&t.db, 0).unwrap()), "three z\n");
    // back to 1: the same sources as before, the live pointer moved, nothing was rewritten
    let from = promote(&reg, &t.db, 1).unwrap();
    assert_eq!(from, 3);
    assert_eq!(run_greet(&reg.current(&t.db, 0).unwrap()), "one z\n");
    let (meta, versions) = reg.versions(&t.db).unwrap();
    assert_eq!((meta.live, meta.latest, versions.len()), (1, 3, 3), "all three are still kept");
    // and forward again
    promote(&reg, &t.db, 3).unwrap();
    assert_eq!(run_greet(&reg.current(&t.db, 0).unwrap()), "three z\n");
}

#[test]
fn the_live_version_and_the_last_n_are_kept_and_the_rest_go() {
    let t = mkdb();
    let reg = Registry::new(t.db.catalog().scope);
    reg.set_keep(3);
    let v1 = candidate(&reg, &t.db, &[("greet", GREET1)], vec![], None).unwrap();
    promote(&reg, &t.db, v1).unwrap();
    for i in 2..=7 {
        let src = format!("subroutine greet(who)\n   print 'v{} ':who\n   return\nend\n", i);
        candidate(&reg, &t.db, &[("greet", &src)], vec![], None).unwrap();
    }
    let kept: Vec<u64> = reg.versions(&t.db).unwrap().1.iter().map(|v| v.version).collect();
    assert_eq!(kept, vec![7, 6, 5, 1], "the last 3 and the live one (1)");
    // everything of a pruned version is gone from the store, not only its meta
    let snap = t.db.store().snapshot().unwrap();
    let meta = read_meta(&snap.as_ref()).unwrap();
    assert!(read_version(&snap.as_ref(), &meta, 2).unwrap().is_none());
    assert!(read_version(&snap.as_ref(), &meta, 4).unwrap().is_none());
    assert!(read_version(&snap.as_ref(), &meta, 5).unwrap().is_some() && read_version(&snap.as_ref(), &meta, 1).unwrap().is_some());
    for space in [store::ks::PROGRAMS, store::ks::PROJECT_FILES, store::ks::DEPLOY_VERSIONS, store::ks::DEPLOY_FROZEN] {
        let leftovers = store::Reader::range(t.db.store().as_ref(), space, Some(b"v/00000002"), Some(b"v/00000003"), store::Direction::Forward, None).unwrap();
        assert!(leftovers.is_empty(), "{} keys of version 2 remain in keyspace {}", leftovers.len(), space);
    }
    assert!(matches!(promote(&reg, &t.db, 2), Err(PromoteError::NotFound(_))), "a pruned version cannot be promoted");
    // once 7 is live, version 1 is no longer protected: it goes with the others at the next prune
    promote(&reg, &t.db, 7).unwrap();
    candidate(&reg, &t.db, &[("greet", GREET2)], vec![], None).unwrap();
    let kept: Vec<u64> = list_versions(&t.db.store().snapshot().unwrap().as_ref()).unwrap().iter().map(|v| v.version).collect();
    assert_eq!(kept, vec![8, 7, 6], "the last 3 (7 is live)");
}

#[test]
fn project_files_and_frozen_forms_are_stored_with_the_version_and_change_its_digest() {
    let t = mkdb();
    let reg = Registry::new(t.db.catalog().scope);
    let form = ProjectFile { kind: "form".into(), name: "orders".into(), text: "{\"webmv\":1,\"file\":\"ORDERS\"}".into() };
    let app = ProjectFile { kind: "app".into(), name: "sales".into(), text: "{}".into() };
    let frozen = "[{\"name\":\"orders\",\"fields\":[]}]";
    candidate(&reg, &t.db, &[("greet", GREET1)], vec![form.clone(), app.clone()], Some(frozen)).unwrap();
    candidate(&reg, &t.db, &[("greet", GREET1)], vec![form.clone(), app.clone()], None).unwrap();
    candidate(&reg, &t.db, &[("greet", GREET1)], vec![], None).unwrap();
    let l1 = reg.load_version(&t.db, 1, 0).unwrap();
    assert_eq!(l1.files.len(), 2);
    assert_eq!(l1.frozen.as_deref(), Some(frozen));
    assert_eq!(l1.file("form", "orders").map(|f| f.text.as_str()), Some(form.text.as_str()));
    let (d1, d2, d3) = (l1.digest.clone(), reg.load_version(&t.db, 2, 0).unwrap().digest.clone(), reg.load_version(&t.db, 3, 0).unwrap().digest.clone());
    assert!(d1 != d2 && d2 != d3 && d1 != d3, "the frozen forms and the files are in the digest: {} {} {}", d1, d2, d3);
    // the manifest names each thing with its digest, and the frozen forms by name
    let m = l1.manifest();
    assert!(m.contains_key("program/greet") && m.contains_key("form/orders") && m.contains_key("app/sales") && m.contains_key("frozen/orders"), "{:?}", m);
    // the same bundle again has the same digest
    candidate(&reg, &t.db, &[("greet", GREET1)], vec![form, app], Some(frozen)).unwrap();
    assert_eq!(reg.load_version(&t.db, 4, 0).unwrap().digest, d1);
}

#[test]
fn the_layout_before_candidates_becomes_version_1_and_live() {
    let t = mkdb();
    // write what an earlier version wrote: `src/<name>` and a `meta` holding {"version": 3}
    let mut b = Batch::new();
    b.put(store::ks::PROGRAMS, b"src/greet", GREET1.as_bytes());
    b.put(store::ks::PROGRAMS, b"src/main", b"call greet('x')\n");
    b.put(store::ks::DEPLOYMENT, b"meta", b"{\"version\":3,\"at\":1000,\"by\":\"old\",\"count\":2}");
    t.db.commit(b, &[]).unwrap();
    // it reads as it did before, from any view
    let (v, s) = read_sources(t.db.store().as_ref()).unwrap();
    assert_eq!((v, s.len()), (3, 2));
    // a registry that opens it migrates: that deployment is version 1, live
    let reg = Registry::new(t.db.catalog().scope);
    let l = reg.current(&t.db, 0).unwrap();
    assert_eq!(l.version, 1);
    assert_eq!(run_greet(&l), "one z\n");
    let (meta, versions) = reg.versions(&t.db).unwrap();
    assert_eq!((meta.live, meta.latest, versions.len()), (1, 1, 1));
    assert_eq!(versions[0].by, "old");
    // the old keys are gone, nothing is stored twice
    assert!(store::Reader::get(t.db.store().as_ref(), store::ks::PROGRAMS, b"src/greet").unwrap().is_none());
    // and it goes on from there: the next deploy is version 2, a candidate
    assert_eq!(candidate(&reg, &t.db, &[("greet", GREET2)], vec![], None).unwrap(), 2);
    assert_eq!(reg.current(&t.db, 0).unwrap().version, 1);
    // migrating twice is harmless (a second registry, a restart)
    assert_eq!(Registry::new(t.db.catalog().scope).current(&t.db, 0).unwrap().version, 1);
    // the migration is in the audit trail
    let entries = t.db.journals().audit.entries(0, 1000).unwrap();
    assert!(entries.iter().any(|(_, e)| String::from_utf8_lossy(&e.record_id).contains("migrated")), "no audit entry for the migration");
}

#[test]
fn deploy_for_local_administration_is_a_candidate_and_a_promotion_in_one() {
    let t = mkdb();
    let reg = Registry::new(t.db.catalog().scope);
    let b = vec![("greet".to_string(), GREET1.to_string())];
    let d = reg.deploy(&t.db, &b, "tester", "local", 0).unwrap();
    assert_eq!((d.loaded.version, stored_version(t.db.store().as_ref()).unwrap()), (1, 1));
    // the audit trail has both acts
    let entries = t.db.journals().audit.entries(0, 1000).unwrap();
    let said: Vec<String> = entries.iter().map(|(_, e)| String::from_utf8_lossy(&e.record_id).into_owned()).collect();
    assert!(said.iter().any(|s| s.contains("deploy v1 (candidate)")) && said.iter().any(|s| s.contains("promote v1")), "{:?}", said);
}
