// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The trust listing walks every stored trust: a trusted program whose stored source the language no longer accepts is listed,
//! marked `compiles: false` with its first problem's code and `needs conversion: tfmd basic convert NAME`, its trust untouched.

use auth::jx::Get;
use crypto::SecretKey;
use programs::approve;
use programs::deploy::Registry;
use std::path::Path;
use store::ks::PROGRAMS;
use store::Batch;
use text::json;

const GOOD: &str = "subroutine payroll(n) runs as developer\n   total = n\nend subroutine\n";
const GOOD2: &str = "subroutine other(n) runs as developer\n   total = n + 1\nend subroutine\n";
// a form the current language refuses: a READ ... ELSE block closed by a bare END in a program that uses the new closers (B0240)
const OLD: &str = "subroutine payroll(n) runs as developer\n   f = 'ORDERS'\n   read x from f, 'k' else\n      total = 1\n   end\n   if n = 0 then\n      total = 2\n   end if\nend subroutine\n";

struct Tmp(std::path::PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn setup(tag: &str) -> (Tmp, db::Database) {
    let dir = std::path::PathBuf::from(format!("/home/don/vs/trust-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let d = db::Database::create(&dir.join("main"), &SecretKey::generate()).unwrap();
    (Tmp(dir), d)
}

fn trust(d: &db::Database, reg: &Registry, name: &str) {
    let loaded = reg.current(d, d.catalog().state().version).unwrap();
    let digest = loaded.infos[name].digest.clone();
    let req = approve::Request { name: name.to_string(), digest, definer: true, os: false, paths: Vec::new() };
    approve::approve(d, &loaded, &req, Path::new("/home/don/vs"), "tester", "local").unwrap();
}

#[test]
fn a_trusted_program_that_no_longer_compiles_is_still_listed_marked_in_text_and_json() {
    let (tmp, d) = setup("a");
    let reg = Registry::new(d.catalog().scope);
    let cv = d.catalog().state().version;
    let v = reg.deploy(&d, &[("payroll".to_string(), GOOD.to_string()), ("other".to_string(), GOOD2.to_string())], "tester", "local", cv).unwrap().loaded.version;
    trust(&d, &reg, "payroll");
    trust(&d, &reg, "other");
    let before = approve::list(d.store().as_ref()).unwrap();
    assert_eq!(before.len(), 2);
    // the stored source of the live version is now one the current language refuses (as after an upgrade)
    let mut b = Batch::new();
    b.put(PROGRAMS, format!("v/{:08}/src/payroll", v).as_bytes(), OLD.as_bytes());
    d.commit(b, &[]).unwrap();
    let fresh = Registry::new(d.catalog().scope);
    let loaded = fresh.current(&d, cv).unwrap();
    assert!(!loaded.infos.contains_key("payroll") && loaded.infos.contains_key("other"), "{:?}", loaded.problems);
    let trusts = approve::list(d.store().as_ref()).unwrap();
    assert_eq!(trusts, before, "the trust is kept as it was");
    // (names stage 2 part B: `read x from f, id` is refused first, B0258; the bare `end` that closes it is B0240 as before)
    assert_eq!(approve::compile_problem(&loaded, "payroll").as_deref(), Some("B0258"), "{:?}", loaded.problems);
    assert_eq!(approve::compile_problem(&loaded, "other"), None);

    // text: the compiling one as ever, the other marked
    let text = approve::listing(&loaded, &trusts, false);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{}", text);
    let other = lines.iter().find(|l| l.starts_with("other\t")).unwrap();
    assert!(other.starts_with("other\tsubroutine\tdeveloper\t") && other.ends_with("\ttrusted"), "{}", other);
    let pay = lines.iter().find(|l| l.starts_with("payroll\t")).unwrap();
    assert!(pay.ends_with("needs conversion: tfmd basic convert payroll"), "{}", pay);

    // json
    let j = json::parse(&approve::listing(&loaded, &trusts, true)).unwrap();
    let items = j.arr("items").unwrap();
    assert_eq!(items.len(), 2);
    let p = items.iter().find(|i| i.str("name") == Some("payroll")).unwrap();
    assert_eq!(p.boolean("compiles"), Some(false));
    assert_eq!(p.str("problem"), Some("B0258"));
    let o = items.iter().find(|i| i.str("name") == Some("other")).unwrap();
    assert_eq!(o.boolean("compiles"), Some(true));
    assert_eq!(o.str("trust"), Some("trusted"));
    assert!(o.get("problem").is_some_and(|x| matches!(x, json::Json::Null)));
    drop(d);
    drop(tmp);
}

#[test]
fn a_trust_of_a_program_not_deployed_at_all_is_listed_as_not_deployed() {
    let (tmp, d) = setup("b");
    let reg = Registry::new(d.catalog().scope);
    let cv = d.catalog().state().version;
    reg.deploy(&d, &[("payroll".to_string(), GOOD.to_string())], "tester", "local", cv).unwrap();
    trust(&d, &reg, "payroll");
    reg.deploy(&d, &[("other".to_string(), GOOD2.to_string())], "tester", "local", cv).unwrap();
    let loaded = reg.current(&d, cv).unwrap();
    let trusts = approve::list(d.store().as_ref()).unwrap();
    let text = approve::listing(&loaded, &trusts, false);
    assert!(text.contains("payroll\t-\t-\t") && text.contains("\tnot deployed"), "{}", text);
    assert!(text.contains("other\tsubroutine\tdeveloper\t") && text.contains("\tnot trusted"), "{}", text);
    let j = json::parse(&approve::listing(&loaded, &trusts, true)).unwrap();
    let p = j.arr("items").unwrap().iter().find(|i| i.str("name") == Some("payroll")).unwrap().clone();
    assert_eq!(p.boolean("compiles"), Some(false));
    assert!(p.get("problem").is_some_and(|x| matches!(x, json::Json::Null)));
    drop(d);
    drop(tmp);
}
