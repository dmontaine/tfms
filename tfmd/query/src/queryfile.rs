// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A saved query file (`queries/NAME.query.json`) written in the new words: the sentence converted (`convert`), the tree's retired members
//! renamed (`when` is `values_where`, `det_supp` and `id_supp` are `no_detail` and `no_id`, `sample` is `limit`, `save` goes, the verb `sort`
//! is `list`, the operator `is_missing` is `is_empty`).  The text is edited in place, so a file with nothing old in it comes back byte for byte
//! and the rest of a file that has keeps its layout.

use crate::convert::convert_with;
use crate::parse::Edit;
use catalog::State;

#[derive(Debug, Clone)]
struct Member {
    path: Vec<String>,
    key: String,
    kstart: usize,
    kend: usize,
    vstart: usize,
    vend: usize,
    /// The decoded value when it is a string.
    vstr: Option<String>,
    /// The raw text of a value that is not a string, object or array.
    vraw: Option<String>,
}

fn json_unescape(raw: &str) -> String {
    let mut out = String::new();
    let mut it = raw.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('u') => {
                let hex: String = it.by_ref().take(4).collect();
                let mut cp = u32::from_str_radix(&hex, 16).unwrap_or(0xfffd);
                if (0xd800..0xdc00).contains(&cp) {
                    let mut look = it.clone();
                    if look.next() == Some('\\') && look.next() == Some('u') {
                        let low: String = look.by_ref().take(4).collect();
                        if let Ok(l) = u32::from_str_radix(&low, 16) {
                            if (0xdc00..0xe000).contains(&l) {
                                cp = 0x10000 + ((cp - 0xd800) << 10) + (l - 0xdc00);
                                it = look;
                            }
                        }
                    }
                }
                out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
            }
            Some(o) => out.push(o),
            None => {}
        }
    }
    out
}

fn json_quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            '\r' => o.push_str("\\r"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn string_end(b: &[u8], mut i: usize) -> Option<usize> {
    i += 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// The members of every object of a JSON text, with where each one stands.
fn scan_members(text: &str) -> Option<Vec<Member>> {
    let b = text.as_bytes();
    let mut i = 0;
    let mut out: Vec<Member> = Vec::new();
    // each open container: whether it is an object, and the path of keys that led to it
    let mut stack: Vec<(bool, Vec<String>)> = Vec::new();
    let skip_ws = |i: &mut usize| {
        while *i < b.len() && b[*i].is_ascii_whitespace() {
            *i += 1;
        }
    };
    skip_ws(&mut i);
    if i >= b.len() || b[i] != b'{' {
        return None;
    }
    stack.push((true, Vec::new()));
    i += 1;
    loop {
        skip_ws(&mut i);
        let top = stack.last()?.clone();
        if i >= b.len() {
            return None;
        }
        if matches!(b[i], b'}' | b']') {
            stack.pop();
            i += 1;
            if stack.is_empty() {
                return Some(out);
            }
            skip_ws(&mut i);
            if i < b.len() && b[i] == b',' {
                i += 1;
            }
            continue;
        }
        if top.0 {
            if b[i] != b'"' {
                return None;
            }
            let kend = string_end(b, i)?;
            let key = json_unescape(&text[i + 1..kend - 1]);
            let kstart = i;
            i = kend;
            skip_ws(&mut i);
            if i >= b.len() || b[i] != b':' {
                return None;
            }
            i += 1;
            skip_ws(&mut i);
            let vstart = i;
            let path = top.1.clone();
            match *b.get(i)? {
                c @ (b'{' | b'[') => {
                    let mut inner = path.clone();
                    inner.push(key.clone());
                    out.push(Member { path, key, kstart, kend, vstart, vend: vstart, vstr: None, vraw: None });
                    stack.push((c == b'{', inner));
                    i += 1;
                    continue;
                }
                b'"' => {
                    let vend = string_end(b, i)?;
                    out.push(Member { path, key, kstart, kend, vstart, vend, vstr: Some(json_unescape(&text[vstart + 1..vend - 1])), vraw: None });
                    i = vend;
                }
                _ => {
                    let mut j = i;
                    while j < b.len() && !matches!(b[j], b',' | b'}' | b']') && !b[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    out.push(Member { path, key, kstart, kend, vstart, vend: j, vstr: None, vraw: Some(text[i..j].to_string()) });
                    i = j;
                }
            }
        } else {
            match b[i] {
                c @ (b'{' | b'[') => {
                    let mut inner = top.1.clone();
                    inner.push("[]".into());
                    stack.push((c == b'{', inner));
                    i += 1;
                    continue;
                }
                b'"' => i = string_end(b, i)?,
                _ => {
                    while i < b.len() && !matches!(b[i], b',' | b'}' | b']') {
                        i += 1;
                    }
                }
            }
        }
        skip_ws(&mut i);
        if i < b.len() && b[i] == b',' {
            i += 1;
        }
    }
}

/// The span to cut to remove a member (of a scalar value) from its object: the member and one comma beside it.
fn pair_span(text: &str, m: &Member) -> (usize, usize) {
    let b = text.as_bytes();
    let mut after = m.vend;
    while after < b.len() && b[after].is_ascii_whitespace() {
        after += 1;
    }
    if after < b.len() && b[after] == b',' {
        after += 1;
        while after < b.len() && b[after].is_ascii_whitespace() {
            after += 1;
        }
        return (m.kstart, after);
    }
    let mut before = m.kstart;
    while before > 0 && b[before - 1].is_ascii_whitespace() {
        before -= 1;
    }
    if before > 0 && b[before - 1] == b',' {
        before -= 1;
        while before > 0 && b[before - 1].is_ascii_whitespace() {
            before -= 1;
        }
        return (before, m.vend);
    }
    (m.kstart, m.vend)
}

fn tree_level(m: &Member) -> bool {
    m.path.len() == 1 && m.path[0] == "tree"
}

/// A saved query file in the new words.  Returns the new text and a note for each change; `Err` names what could not be converted.
pub fn convert_query_file(text: &str, st: Option<&State>) -> Result<(String, Vec<String>), String> {
    let mut text = text.to_string();
    let mut notes: Vec<String> = Vec::new();
    let not_object = || "the file is not a JSON object".to_string();
    for _ in 0..64 {
        let members = scan_members(&text).ok_or_else(not_object)?;
        // 1. a member to remove or fold: one at a time, because the commas around neighbours overlap
        let mut acted = false;
        for m in members.iter().filter(|m| tree_level(m)) {
            match m.key.as_str() {
                "save" if matches!(m.vraw.as_deref(), Some("false") | Some("null")) => {
                    let (a, b) = pair_span(&text, m);
                    text.replace_range(a..b, "");
                    notes.push("removed the tree's member save (a held result is kept with POST /dbs/{db}/results/{id}/save)".into());
                    acted = true;
                }
                "save" => return Err("the tree keeps its list with save: true; there is no such member now - keep a held result with POST /dbs/{db}/results/{id}/save".into()),
                "sample" => {
                    let n = m.vraw.as_deref().filter(|r| *r != "null").and_then(|r| r.parse::<u64>().ok());
                    let limit = members.iter().find(|x| tree_level(x) && x.key == "limit");
                    match (n, limit) {
                        (None, _) => {
                            let (a, b) = pair_span(&text, m);
                            text.replace_range(a..b, "");
                            notes.push("removed the tree's member sample (it was null)".into());
                            acted = true;
                        }
                        (Some(n), Some(l)) => {
                            let keep = match l.vraw.as_deref().and_then(|r| r.parse::<u64>().ok()) {
                                Some(lim) => n.min(lim),
                                None => n,
                            };
                            // the later member first, so the earlier offsets stay right
                            let (sa, sb) = pair_span(&text, m);
                            if m.kstart > l.kstart {
                                text.replace_range(sa..sb, "");
                                text.replace_range(l.vstart..l.vend, &keep.to_string());
                            } else {
                                text.replace_range(l.vstart..l.vend, &keep.to_string());
                                let again = scan_members(&text).ok_or_else(not_object)?;
                                if let Some(sm) = again.iter().find(|x| tree_level(x) && x.key == "sample") {
                                    let (a, b) = pair_span(&text, sm);
                                    text.replace_range(a..b, "");
                                }
                            }
                            notes.push("the tree's sample and limit are one limit now (the smaller)".into());
                            acted = true;
                        }
                        (Some(_), None) => {}
                    }
                }
                _ => {}
            }
            if acted {
                break;
            }
        }
        if acted {
            continue;
        }
        // 2. renames and sentences, all at once
        let mut edits: Vec<Edit> = Vec::new();
        for m in &members {
            if tree_level(m) {
                let new = match m.key.as_str() {
                    "when" => Some("values_where"),
                    "det_supp" => Some("no_detail"),
                    "id_supp" => Some("no_id"),
                    "sample" => Some("limit"),
                    _ => None,
                };
                if let Some(n) = new {
                    edits.push(Edit { start: m.kstart, end: m.kend, with: json_quote(n) });
                    notes.push(format!("the tree's member {} is {} now", m.key, n));
                }
                if m.key == "verb" && m.vstr.as_deref() == Some("sort") {
                    edits.push(Edit { start: m.vstart, end: m.vend, with: "\"list\"".into() });
                    notes.push("the tree's verb sort is list now".into());
                }
            }
            if m.path.first().is_some_and(|p| p == "tree") && m.key == "op" && m.vstr.as_deref() == Some("is_missing") {
                edits.push(Edit { start: m.vstart, end: m.vend, with: "\"is_empty\"".into() });
                notes.push("the operator is_missing is is_empty now".into());
            }
            if m.path.is_empty() && m.key == "sentence" {
                if let Some(s) = &m.vstr {
                    let c = convert_with(s, st).map_err(|e| format!("the sentence cannot be converted: {}", e))?;
                    if c.sentence != *s {
                        edits.push(Edit { start: m.vstart, end: m.vend, with: json_quote(&c.sentence) });
                        notes.extend(c.notes.iter().map(|n| format!("sentence: {}", n)));
                    }
                }
            }
        }
        edits.sort_by_key(|e| std::cmp::Reverse(e.start));
        for e in &edits {
            text.replace_range(e.start..e.end, &e.with);
        }
        break;
    }
    // a tree's bare group column is written with its group, as a sentence's is (needs the catalog)
    if let Some(st) = st {
        if let Some((new, n)) = qualify_tree_paths(&text, st) {
            text = new;
            notes.extend(n);
        }
    }
    Ok((text, notes))
}

/// The `path` arrays of a tree, in the order they stand: (names, written inside a group's rows or a WHEN, where the arrays stand).
fn tree_paths(j: &text::json::Json, inside_rows: bool, in_tree: bool, out: &mut Vec<(Vec<String>, bool, bool)>) {
    use text::json::Json;
    match j {
        Json::Obj(m) => {
            for (k, v) in m {
                if k == "path" {
                    if let Json::Arr(a) = v {
                        out.push((a.iter().filter_map(|x| if let Json::Str(s) = x { Some(s.clone()) } else { None }).collect(), inside_rows, in_tree));
                        continue;
                    }
                }
                tree_paths(v, inside_rows || matches!(k.as_str(), "group" | "every" | "values_where" | "when"), in_tree || k == "tree", out);
            }
        }
        Json::Arr(a) => a.iter().for_each(|x| tree_paths(x, inside_rows, in_tree, out)),
        _ => {}
    }
}

/// The byte spans of the arrays that are the value of a `"path"` key, in the order they stand.
fn path_array_spans(text: &str) -> Vec<(usize, usize)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'"' {
            i += 1;
            continue;
        }
        let Some(end) = string_end(b, i) else { break };
        if &text[i..end] == "\"path\"" {
            let mut j = end;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if b.get(j) == Some(&b':') {
                j += 1;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if b.get(j) == Some(&b'[') {
                    if let Some(close) = text[j..].find(']') {
                        out.push((j, j + close + 1));
                    }
                }
            }
        }
        i = end;
    }
    out
}

fn qualify_tree_paths(text: &str, st: &State) -> Option<(String, Vec<String>)> {
    use catalog::jx::Get;
    let j = text::json::parse(text).ok()?;
    let tree = j.get("tree")?;
    let file = match tree.get("file") {
        Some(text::json::Json::Str(s)) => s.clone(),
        _ => return None,
    };
    let def = st.file(&file).ok().flatten()?.def.clone()?;
    let mut paths = Vec::new();
    tree_paths(&j, false, false, &mut paths);
    // the arrays stand in the text in the order the members of the document do
    let spans = path_array_spans(text);
    if spans.len() != paths.len() {
        return None;
    }
    let mut out = text.to_string();
    let mut notes = Vec::new();
    for ((names, inside, in_tree), (a, b)) in paths.iter().zip(spans.iter()).rev() {
        let [name] = names.as_slice() else { continue };
        if *inside || !*in_tree || name.eq_ignore_ascii_case("ID") {
            continue;
        }
        let Some(group) = def.field(name).and_then(|f| f.group.clone()) else { continue };
        out.replace_range(*a..*b, &format!("[{}, {}]", json_quote(&group), json_quote(name)));
        notes.push(format!("the tree's path [\"{}\"] is [\"{}\", \"{}\"] now (a group's column is written with its group)", name, group, name));
    }
    if notes.is_empty() {
        None
    } else {
        notes.reverse();
        Some((out, notes))
    }
}
