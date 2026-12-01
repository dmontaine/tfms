// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The studio's interface catalogs and their loader, served beside the console's files: the module
//! `/console/i18n.js`, the built-in English catalog `/console/i18n/en.json`, the list of languages on
//! offer `/console/i18n/index.json`, and any other catalog an operator put in the `i18n_dir`
//! directory (`<lang>.json`), so a language is added without rebuilding the server.

use std::path::Path;

use auth::jx::Get;
use text::json;

const JS: &[u8] = include_bytes!("../../console/assets/i18n.js");
const UI: &[u8] = include_bytes!("../../console/assets/i18nui.js");
const EN: &[u8] = include_bytes!("../../console/i18n/en.json");

/// A file answered for a request: its content type and bytes.
pub struct Served {
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
}

/// True for a language code the server will name a file for: `en`, `fr-CA`, `zh-Hant` (letters, digits and
/// hyphens only, so a code can never name another path).
pub fn valid_lang(l: &str) -> bool {
    if l.is_empty() || l.len() > 35 {
        return false;
    }
    let mut parts = l.split('-');
    let first = parts.next().unwrap_or("");
    if !(2..=3).contains(&first.len()) || !first.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    parts.all(|p| (2..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// A catalog of the operator's directory, when it is one: valid JSON with `meta.lang` and `messages`.
fn read_catalog(dir: &Path, lang: &str) -> Option<(Vec<u8>, String)> {
    if !valid_lang(lang) || lang == "en" {
        return None;
    }
    let bytes = std::fs::read(dir.join(format!("{}.json", lang))).ok()?;
    let j = json::parse(std::str::from_utf8(&bytes).ok()?).ok()?;
    let meta = j.get("meta")?;
    meta.str("lang")?;
    j.get("messages")?;
    let name = meta.str("name").unwrap_or(lang).to_string();
    Some((bytes, name))
}

fn index(dir: Option<&Path>) -> Vec<u8> {
    let mut langs = vec![("en".to_string(), "English".to_string())];
    if let Some(d) = dir {
        let mut found: Vec<(String, String)> = std::fs::read_dir(d)
            .map(|rd| {
                rd.filter_map(|e| {
                    let name = e.ok()?.file_name().into_string().ok()?;
                    let lang = name.strip_suffix(".json")?.to_string();
                    let (_, n) = read_catalog(d, &lang)?;
                    Some((lang, n))
                })
                .collect()
            })
            .unwrap_or_default();
        found.sort();
        langs.extend(found);
    }
    let items = langs
        .iter()
        .map(|(l, n)| {
            let (mut a, mut b) = (String::new(), String::new());
            json::write_string(&mut a, l);
            json::write_string(&mut b, n);
            format!("{{\"lang\":{},\"name\":{}}}", a, b)
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("{{\"languages\":[{}]}}", items).into_bytes()
}

/// The file for a request path, or None when the path is not one of these files.
pub fn find(dir: Option<&Path>, path: &str) -> Option<Served> {
    const CT_JS: &str = "text/javascript; charset=utf-8";
    const CT_JSON: &str = "application/json; charset=utf-8";
    if path == "/console/i18n.js" {
        return Some(Served { content_type: CT_JS, bytes: JS.to_vec() });
    }
    if path == "/console/i18nui.js" {
        return Some(Served { content_type: CT_JS, bytes: UI.to_vec() });
    }
    let file = path.strip_prefix("/console/i18n/")?;
    match file {
        "en.json" => Some(Served { content_type: CT_JSON, bytes: EN.to_vec() }),
        "index.json" => Some(Served { content_type: CT_JSON, bytes: index(dir) }),
        _ => {
            let lang = file.strip_suffix(".json")?;
            let (bytes, _) = read_catalog(dir?, lang)?;
            Some(Served { content_type: CT_JSON, bytes })
        }
    }
}
