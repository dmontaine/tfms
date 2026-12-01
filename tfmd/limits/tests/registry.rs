// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The limits registry agrees with itself and with the page: every row is whole, every row that says a test
//! proves it names a test that exists, the documentation page `docs/limits.md` holds exactly the tables the
//! registry makes (so the page cannot drift from the code), and the JSON the command and the API give is the
//! registry's.

use limits::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The text of every Rust source file of the workspace (not the build directory).
fn all_sources() -> String {
    fn walk(dir: &Path, out: &mut String) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name();
            if p.is_dir() {
                if name != "target" && name != ".git" && name != "node_modules" {
                    walk(&p, out);
                }
            } else if p.extension().is_some_and(|x| x == "rs") {
                if let Ok(t) = std::fs::read_to_string(&p) {
                    out.push_str(&t);
                    out.push('\n');
                }
            }
        }
    }
    let mut s = String::new();
    walk(&workspace(), &mut s);
    s
}

#[test]
fn every_row_is_whole_and_agrees_with_itself() {
    let mut ids = BTreeSet::new();
    for l in ALL {
        assert!(ids.insert(l.id), "{} is in the table twice", l.id);
        assert!(l.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_'), "{}", l.id);
        assert!(!l.name.is_empty() && !l.bounds.is_empty() && !l.at_limit.is_empty(), "{} says what it is, bounds and what happens", l.id);
        assert!(Area::ALL.contains(&l.area));
        match l.value {
            Value::Num(_) => {}
            Value::Text(t) => assert!(!t.is_empty(), "{}", l.id),
            Value::Unbounded(by) => assert!(!by.is_empty(), "{} says what bounds it", l.id),
        }
        // a limit that is no number of tfmd's own has nothing enforced here
        if matches!(l.value, Value::Unbounded(_)) {
            assert_eq!(l.proof, Proof::NotEnforced, "{}", l.id);
            assert!(!UNTESTED.iter().any(|(id, _)| *id == l.id), "{}: an unbounded row is not an untested limit", l.id);
        }
        if let Source::Setting { min, max, .. } = l.source {
            assert!(min <= max, "{}", l.id);
        }
    }
    for a in Area::ALL {
        assert!(ALL.iter().any(|l| l.area == a), "{} has no limit", a.title());
        assert!(a.practice().ends_with('.') && a.practice().len() > 40, "{} says what it means in practice", a.title());
    }
    // the untested list names rows that exist, that tfmd enforces and that nothing proves
    for (id, why) in UNTESTED {
        let l = find(id).unwrap_or_else(|| panic!("{} is in UNTESTED and not in the table", id));
        assert_eq!(l.proof, Proof::NotEnforced, "{} is listed as untested and has a proof", id);
        assert!(why.len() > 10, "{} says why it has no boundary test", id);
    }
    // every row that is not a boundary or check has a reason to be none: it is untested (listed) or not a refusal
    let untested = ALL.iter().filter(|l| l.proof_word() == "untested").count();
    assert_eq!(untested, UNTESTED.len());
}

#[test]
fn every_proof_names_a_test_that_exists() {
    let src = all_sources();
    let mut names = BTreeSet::new();
    for l in ALL {
        match l.proof {
            Proof::Boundary(t) | Proof::CheckFn(t) | Proof::Engine(t) => {
                names.insert(t);
            }
            Proof::NotEnforced => {}
        }
    }
    assert!(names.len() >= 12, "{} tests prove the limits", names.len());
    for t in names {
        assert!(src.contains(&format!("fn {}(", t)), "no test function {} in the workspace: a row names a test that does not exist", t);
    }
}

#[test]
fn the_page_holds_the_tables_the_registry_makes() {
    let page = std::fs::read_to_string(workspace().join("../docs/limits.md")).expect("docs/limits.md");
    let begin = "<!-- limits-table:begin -->\n";
    let from = page.find(begin).expect("the begin marker") + begin.len();
    let to = page.find("<!-- limits-table:end -->").expect("the end marker");
    assert_eq!(&page[from..to], docs_body(), "docs/limits.md holds tables that are not the registry's: `tfmd limits table` prints them");
    // the index of the documentation names the page
    let readme = std::fs::read_to_string(workspace().join("../docs/README.md")).unwrap();
    assert!(readme.contains("[limits.md](limits.md)"), "docs/README.md lists the page");
}

#[test]
fn the_json_is_the_registry() {
    let j = text::json::parse(&json()).expect("valid JSON");
    let text::json::Json::Obj(top) = j else { panic!("an object") };
    let Some((_, text::json::Json::Arr(items))) = top.iter().find(|(k, _)| k == "limits") else { panic!("limits is a list") };
    assert_eq!(items.len(), ALL.len());
    for (item, l) in items.iter().zip(ALL) {
        let text::json::Json::Obj(m) = item else { panic!("an object") };
        let get = |k: &str| m.iter().find(|(n, _)| n == k).map(|(_, v)| v);
        assert_eq!(get("id"), Some(&text::json::Json::Str(l.id.to_string())));
        match l.value {
            Value::Num(v) => assert_eq!(get("value"), Some(&text::json::Json::Num(v.to_string())), "{}", l.id),
            Value::Text(t) => assert_eq!(get("value"), Some(&text::json::Json::Str(t.to_string())), "{}", l.id),
            Value::Unbounded(_) => assert_eq!(get("value"), Some(&text::json::Json::Null), "{}", l.id),
        }
        assert_eq!(get("changeable"), Some(&text::json::Json::Bool(l.changeable())), "{}", l.id);
        for k in ["area", "name", "bounds", "unit", "bounded_by", "source", "at_limit", "note", "proof"] {
            assert!(get(k).is_some(), "{} has no {}", l.id, k);
        }
    }
}

#[test]
fn the_new_limits_are_in_the_table_at_their_delivered_values() {
    // the limits tfmd did not have before the registry; each is delivered at the value below and has its own refusal
    assert_eq!(find("person.tokens").and_then(|l| l.number()), Some(100));
    assert_eq!(find("person.sessions").and_then(|l| l.number()), Some(200));
    assert!(find("person.tokens").unwrap().at_limit.contains("token.too_many"));
    assert!(find("person.sessions").unwrap().at_limit.contains("session.too_many"));
}
