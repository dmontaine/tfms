// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Robust 2, S1: no tool of the BASIC crates may panic on source that holds multi-byte characters, wherever they stand.  A panic
//! came from slicing text at a byte offset that was not a character boundary (`batch2b.rs`).  Here the book's programs and a set of
//! small ones that exercise the byte-offset code (the old type names, labels, CASE, `s[..]`, formats, interpolation) get a character of 2,
//! 3 and 4 bytes put at every position, and each ASCII character in turn replaced by one; every tool (check, lint, fix, convert, format) must
//! answer without panicking.

use basic_check::*;
use std::panic::{catch_unwind, AssertUnwindSafe};

const CHARS: [&str; 3] = ["\u{e9}", "\u{20ac}", "\u{1f600}"];

/// Programs that reach the byte-offset code: old spellings, local types, labels, CASE, substrings, masks, interpolation.
const SMALL: &[&str] = &[
    "subroutine s(a as string, b as decimal)\n   local x as list, y as string\n   x = a[1, 2]\n   print x 'R2'\n   return\nend\n",
    "local t as string = 'abc'\nfor i = 1 to 3\n   print t[i, 1] : i\nnext i\nbegin case\ncase t = 'a'\n   goto done\ncase 1\n   null\nend case\ndone:\nend\n",
    "x = 1\nif x = 1 then print 'a' else print 'b'\ny = $'total {x + 1} done'\ncrt y\nend\n",
    "function f(n as integer) as string\n   return n 'MD2'\nend\ncrt f(1)\nend\n",
    "execute 'LIST ORDERS WITH STATUS = \"OPEN\" BY.DSND AMOUNT'\nread r from f, id else null\nend\n",
    "a = 'caf\u{e9}'\nb = a cat 'x'\nloop\n   readnext id else exit\nrepeat\nend\n",
];

fn tools(src: &str) {
    let o = Options::default();
    let _ = check_source("t.bas", src, &o);
    let _ = lint_source("t.bas", src, &o);
    let _ = fix_source("t.bas", src, &o);
    let _ = format_source("t.bas", src);
    let _ = convert::convert_source("t.bas", src, &o, None);
}

/// The reported case: the scan for the old type names (`AS string`) stepped through the text a byte at a time and sliced it.
#[test]
fn the_old_type_scan_does_not_slice_inside_a_character() {
    for src in [
        "local \u{e9}x as string\nend\n",
        "local z = '\u{20ac}\u{20ac}', x as string, y as list\nend\n",
        "local z = '\u{1f600}', x as string\nend\n",
        "local z = 'caf\u{e9}\u{20ac}\u{1f600}' : 'x', y as decimal\nend\n",
    ] {
        let ds = check_source("t.bas", src, &Options::default());
        assert!(ds.iter().any(|d| d.code == "B0205"), "the old type names are still found in {:?}: {:?}", src, ds.iter().map(|d| d.code).collect::<Vec<_>>());
    }
}

#[test]
fn no_tool_panics_on_multibyte_characters_at_any_position() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/book/examples_bp/programs");
    let mut sources: Vec<(String, String)> = SMALL.iter().enumerate().map(|(i, s)| (format!("small{}", i), s.to_string())).collect();
    if let Ok(rd) = std::fs::read_dir(dir) {
        let mut files: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "bas")).collect();
        files.sort();
        for p in files {
            if let Ok(s) = std::fs::read_to_string(&p) {
                sources.push((p.file_name().unwrap().to_string_lossy().to_string(), s));
            }
        }
    }
    assert!(sources.len() > 6, "the book's programs are found");
    let found = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let f2 = found.clone();
    let here = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let h2 = here.clone();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let m = f2.lock().unwrap();
        let mut m = m;
        let note = format!("{} ({})", at, h2.lock().unwrap());
        if !m.iter().any(|x| x.starts_with(&at)) {
            m.push(note);
        }
    }));
    let result = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn({
            let here = here.clone();
            move || {
                for (name, src) in &sources {
                    // every position (a small program) or every few bytes (a long one): the character goes in, and replaces what is there
                    let step = if src.len() <= 400 { 1 } else { 1 + src.len() / 120 };
                    for (ci, ch) in CHARS.iter().enumerate() {
                        let mut at = 0;
                        while at <= src.len() {
                            if src.is_char_boundary(at) {
                                let mut ins = src.clone();
                                ins.insert_str(at, ch);
                                *here.lock().unwrap() = format!("{} insert {} at {}", name, ci, at);
                                let _ = catch_unwind(AssertUnwindSafe(|| tools(&ins)));
                                if at < src.len() {
                                    let c = src[at..].chars().next().unwrap();
                                    let mut rep = String::with_capacity(src.len() + 4);
                                    rep.push_str(&src[..at]);
                                    rep.push_str(ch);
                                    rep.push_str(&src[at + c.len_utf8()..]);
                                    *here.lock().unwrap() = format!("{} replace {} at {}", name, ci, at);
                                    let _ = catch_unwind(AssertUnwindSafe(|| tools(&rep)));
                                }
                            }
                            at += step;
                        }
                    }
                }
            }
        })
        .unwrap()
        .join();
    std::panic::set_hook(previous);
    assert!(result.is_ok());
    let found = found.lock().unwrap();
    assert!(found.is_empty(), "panics (location, the case): {:#?}", *found);
}
