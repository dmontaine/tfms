// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! What a promotion changes (studio API section 1): the files added, removed and changed between
//! the live version and the one going live, and every app whose reach changes - an app is
//! reached through its forms (as frozen, fields and capabilities included), its saved queries
//! and the handlers its forms call.

use auth::jx::{self, Get};
use programs::deploy::Loaded;
use std::collections::{BTreeMap, BTreeSet};
use text::json::{self, Json};

/// A digest standing for everything an app reaches in a version.
fn reach(l: &Loaded, app: &str) -> Option<String> {
    let f = l.file("app", app)?;
    let mut text = format!("app {}\n", crate::digest_of(&f.text));
    let man = l.manifest();
    if let Ok(j) = json::parse(&f.text) {
        for item in j.arr("menu").map(|v| v.as_slice()).unwrap_or(&[]) {
            if let Some(form) = item.str("form") {
                text.push_str(&format!("form {} {}\n", form, man.get(&format!("frozen/{}", form)).cloned().unwrap_or_else(|| "none".into())));
                // the handlers it calls, by the digest of their source
                if let Some(Json::Arr(forms)) = l.frozen.as_deref().and_then(|t| json::parse(t).ok()) {
                    for fr in forms.iter().filter(|x| x.str("name") == Some(form)) {
                        for k in ["load", "save"] {
                            if let Some(h) = fr.get("handlers").and_then(|h| h.str(k)) {
                                text.push_str(&format!("handler {} {}\n", h, man.get(&format!("program/{}", h)).cloned().unwrap_or_else(|| "none".into())));
                            }
                        }
                    }
                }
            }
            if let Some(q) = item.str("query") {
                text.push_str(&format!("query {} {}\n", q, man.get(&format!("query/{}", q)).cloned().unwrap_or_else(|| "none".into())));
            }
            // a dashboard: its own file and the saved queries its tiles run
            if let Some(d) = item.str("dashboard") {
                text.push_str(&format!("dashboard {} {}\n", d, man.get(&format!("dashboard/{}", d)).cloned().unwrap_or_else(|| "none".into())));
                if let Some(dj) = l.file("dashboard", d).and_then(|df| json::parse(&df.text).ok()) {
                    for t in dj.arr("tiles").map(|v| v.as_slice()).unwrap_or(&[]) {
                        if let Some(q) = t.str("query") {
                            text.push_str(&format!("query {} {}\n", q, man.get(&format!("query/{}", q)).cloned().unwrap_or_else(|| "none".into())));
                        }
                    }
                }
            }
        }
    }
    Some(crate::digest_of(&text))
}

fn names_of(l: &Loaded, kind: &str) -> BTreeSet<String> {
    l.files.iter().filter(|f| f.kind == kind).map(|f| f.name.clone()).collect()
}

/// The difference between two versions as a JSON document.
pub fn diff(old: &Loaded, new: &Loaded) -> Json {
    let (a, b) = (old.manifest(), new.manifest());
    let added: Vec<&str> = b.keys().filter(|k| !a.contains_key(*k)).map(String::as_str).collect();
    let removed: Vec<&str> = a.keys().filter(|k| !b.contains_key(*k)).map(String::as_str).collect();
    let changed: Vec<&str> = b.iter().filter(|(k, v)| a.get(*k).is_some_and(|o| o != *v)).map(|(k, _)| k.as_str()).collect();
    let mut apps: Vec<Json> = Vec::new();
    let names: BTreeSet<String> = names_of(old, "app").union(&names_of(new, "app")).cloned().collect();
    let mut pairs: BTreeMap<String, &str> = BTreeMap::new();
    for n in &names {
        let (o, nw) = (reach(old, n), reach(new, n));
        let change = match (o, nw) {
            (None, Some(_)) => "added",
            (Some(_), None) => "removed",
            (Some(x), Some(y)) if x != y => "changed",
            _ => continue,
        };
        pairs.insert(n.clone(), change);
    }
    for (n, c) in pairs {
        apps.push(jx::obj(vec![("app", jx::s(&n)), ("change", jx::s(c))]));
    }
    jx::obj(vec![
        ("from", jx::n(old.version)),
        ("to", jx::n(new.version)),
        ("added", jx::arr_s(added)),
        ("removed", jx::arr_s(removed)),
        ("changed", jx::arr_s(changed)),
        ("apps", Json::Arr(apps)),
    ])
}
