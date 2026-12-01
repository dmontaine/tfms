// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The first batch of language enhancements in the checker and the machine-readable reference: the
//! reference names every new statement, word and function (so the IDE, the Claude Code plugin and the
//! browser subset see them), the new diagnostic codes are documented with examples, and the checker's
//! binding of arguments to parameters (named arguments, defaults, BYREF) behaves.

use basic_check::codes::{all_codes, CHECK_CODES};
use basic_check::*;
use basic_syntax::codes::{Severity, SYNTAX_CODES};

fn reference() -> String {
    describe::describe_json().pretty()
}

fn errors(src: &str) -> Vec<String> {
    check_source("t.bas", src, &Options::default()).into_iter().filter(|d| d.severity == Severity::Error).map(|d| format!("{}: {}", d.code, d.message)).collect()
}

#[test]
fn the_reference_lists_every_new_statement_word_and_function() {
    let r = reference();
    for f in ["split", "join", "starts_with", "ends_with", "replace", "min", "max", "clamp", "coalesce", "add_months", "year", "month", "day", "weekday", "add_days", "days_between", "list", "keys", "has"] {
        assert!(r.contains(&format!("\"{}\"", f)), "function {} missing from the reference", f);
    }
    for syntax in ["BEGIN CASE expr", "FINALLY", "LOCAL a, b = 0", "ENUM name", "CONST name", "ADD list, value", "$'text {expr} text'", "{ key: value, ... }", "BYREF", "FOR EACH key, value", "EXIT FOR"] {
        assert!(r.contains(syntax), "syntax {:?} missing from the reference", syntax);
    }
    // the statement table knows ADD and the loop words EXIT / CONTINUE take
    assert!(r.contains("\"name\": \"add\""));
    let exit = r.split("\"name\": \"exit\"").nth(1).expect("exit");
    assert!(exit.split("\"removed\"").next().unwrap().contains("\"for\"") && exit.split("\"removed\"").next().unwrap().contains("\"loop\""));
    // the types and marks
    for t in ["integer", "text", "number", "date", "time", "datetime", "boolean", "json"] {
        assert!(r.split("\"local_types\"").nth(1).unwrap().split(']').next().unwrap().contains(&format!("\"{}\"", t)), "type {}", t);
    }
    assert!(r.split("\"parameter_marks\"").nth(1).unwrap().split(']').next().unwrap().contains("byref"));
    // and the new codes with an example each
    for c in ["B0020", "B0021", "B0022", "B0165", "B0166", "B0167", "B0168", "B0169", "B0170", "B0171", "B0172", "B0173"] {
        assert!(r.contains(&format!("\"{}\"", c)), "code {} missing", c);
    }
}

#[test]
fn every_new_code_is_documented_and_produced_by_its_example() {
    for c in ["B0020", "B0021", "B0022"] {
        let info = SYNTAX_CODES.iter().find(|i| i.code == c).expect(c);
        assert!(!info.explanation.is_empty() && !info.bad.is_empty() && !info.good.is_empty());
        assert!(check_source("t.bas", info.bad, &Options::default()).iter().any(|d| d.code == c));
        assert!(!check_source("t.bas", info.good, &Options::default()).iter().any(|d| d.code == c));
    }
    for c in ["B0165", "B0166", "B0167", "B0168", "B0169", "B0170", "B0171", "B0172", "B0173"] {
        let info = CHECK_CODES.iter().find(|i| i.code == c).expect(c);
        assert!(!info.explanation.is_empty() && !info.bad.is_empty() && !info.good.is_empty(), "{}", c);
        assert!(check_source("t.bas", info.bad, &Options::default()).iter().any(|d| d.code == c), "{} is not produced by its example", c);
        assert!(!check_source("t.bas", info.good, &Options::default()).iter().any(|d| d.code == c), "{} is produced by its corrected example", c);
        assert!(describe::explain(c).unwrap().contains("Corrected"));
    }
    assert!(all_codes().iter().all(|c| c.severity != Severity::Lint || c.code.starts_with("B2")));
}

#[test]
fn a_clean_program_using_every_new_construct_has_no_error() {
    let src = r#"const rate = 0.2
enum status
   open, paid = 5
end enum
local n as integer = 3, label = 'x'
local tags = [1, 2], cfg = { name: 'tfmd', tags: tags }
add tags, 3
begin case n
   case 1 to 4, 7
      print $'low {n}'
   case is > 100
      print 'big'
   case else
      print 'other'
end case
for each k, v in cfg
   if k = 'tags' then continue for
   print $'{k}={v}'
next k
try
   print split('a,b', ',')
catch
   print 'oops'
finally
   print join(tags, '+')
end try
print min(n, 2):max(n, 1):clamp(n, 0, 2):coalesce(label, 'z'):year('2026-11-23'):status.paid
call ship('A1', insured = true)
end
subroutine ship(id, speed = 'STANDARD', insured = false)
   print id:speed:insured
end subroutine
"#;
    let ds = errors(src);
    assert!(ds.is_empty(), "{:?}", ds);
    // and the formatter writes it back to a program with no error
    let f = format_source("t.bas", src).expect("formats");
    assert!(errors(&f).is_empty(), "{:?}\n{}", errors(&f), f);
    assert_eq!(f, format_source("t.bas", &f).unwrap(), "formatting twice gives the same text");
}

#[test]
fn named_arguments_of_a_project_program_are_bound_by_the_checker() {
    let dir = std::env::temp_dir().join(format!("tfmd-chk-{}-named", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ship.bas"), "subroutine ship(id, speed = 'STANDARD', insured = false, byref note)\nnote = id:speed:insured\nreturn\nend\n").unwrap();
    let mut o = Options::default();
    o.project = Project::new(Some(dir.clone()));
    let run = |src: &str| -> Vec<String> { check_source("m.bas", src, &o).into_iter().filter(|d| d.severity == Severity::Error).map(|d| format!("{}: {}", d.code, d.message)).collect() };
    assert!(run("call ship('A', insured = true, note = n)\nprint n\nend\n").is_empty(), "{:?}", run("call ship('A', insured = true, note = n)\nprint n\nend\n"));
    // BYREF reached through a name
    assert!(run("call ship('A', note = 'literal')\nend\n").iter().any(|e| e.starts_with("B0165")));
    // the typo is named, with the closest parameter, and is not also "never assigned"
    let e = run("call ship('A', insure = 1, note = n)\nprint n\nend\n");
    assert!(e.iter().any(|m| m.starts_with("B0167") && m.contains("did you mean INSURED")), "{:?}", e);
    assert!(!e.iter().any(|m| m.starts_with("B0111")), "{:?}", e);
    // a required parameter left out
    assert!(run("call ship(speed = 'x', note = n)\nend\n").iter().any(|e| e.starts_with("B0167") && e.contains("ID")));
    // a callee that is not in the project: nothing is known, a name in the call is a plain variable (so it must exist)
    let e = run("call elsewhere('A', insured = 1)\nend\n");
    assert!(e.iter().any(|m| m.starts_with("B0111") && m.contains("INSURED")), "{:?}", e);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_deployments_sources_stand_in_for_a_project_directory() {
    let mut m = std::collections::BTreeMap::new();
    m.insert("ship".to_string(), "subroutine ship(id, speed = 'STANDARD')\nreturn\nend\n".to_string());
    let mut o = Options::default();
    o.project = Project::from_sources(std::sync::Arc::new(m));
    let ok = check_source("m.bas", "call ship('A', speed = 'FAST')\nend\n", &o);
    assert!(ok.iter().all(|d| d.severity != Severity::Error), "{:?}", ok.iter().map(|d| d.text()).collect::<Vec<_>>());
    let bad = check_source("m.bas", "call ship('A', sped = 'FAST')\nend\n", &o);
    assert!(bad.iter().any(|d| d.code == "B0167"));
}

#[test]
fn existing_code_keeps_its_diagnostics() {
    // the diagnostics of the older programs: a read-never-assigned name, mixed AND / OR, an unknown function
    let ds = check_source("t.bas", "print zzzzzz\nx = a and b or c\ny = nosuchfn(1)\nend\n", &Options::default());
    let codes: Vec<&str> = ds.iter().map(|d| d.code).collect();
    assert!(codes.contains(&"B0111") && codes.contains(&"B0120") && codes.contains(&"B0117"), "{:?}", codes);
    // a comparison passed as an argument, with a name the callee does not have, is not touched
    assert!(errors("a = 1\nb = 2\ncall f(a = b)\nend\n").is_empty());
}
