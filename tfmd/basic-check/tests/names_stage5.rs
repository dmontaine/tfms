// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! Names stage 5 in the checker (rows 29, 30, 181-194 of cleanroom/shared/basic-2b2-names.md): a computed name compiles clean,
//! a `{...}` where a value goes in an `execute` sentence names `using`, a sentence built in a variable stays B0141, and the
//! places that are checked only when the program runs are marked and counted.

use basic_check::{check_source, computed, Catalog, Diagnostic, Options};
use basic_syntax::codes::Severity;

const CATALOG: &str = r#"{"time_zone":"UTC","files":[
 {"name":"customers","fields":[{"name":"name","position":1,"type":"text","shape":"single"}],"relationships":[],"groups":[],"reverse_relationships":[]},
 {"name":"orders","fields":[
   {"name":"odate","position":1,"type":"date","shape":"single"},
   {"name":"amount","position":2,"type":"number(2)","shape":"single"},
   {"name":"status","position":3,"type":"text","shape":"single"},
   {"name":"customer","position":4,"type":"ref","shape":"single","ref":{"file":"customers"}},
   {"name":"product","position":5,"type":"text","shape":"multi","group":"lines"},
   {"name":"qty","position":6,"type":"integer","shape":"multi","group":"lines"},
   {"name":"price","position":7,"type":"number(2)","shape":"multi","group":"lines"},
   {"name":"tags","position":8,"type":"text","shape":"multi"}],
  "relationships":[{"name":"customer"}],"groups":[{"name":"lines","members":["product","qty","price"]}],"reverse_relationships":[]}]}"#;

fn catalog() -> Catalog {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("tfmd-names5-{}-{}", std::process::id(), n));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("catalog.json");
    std::fs::write(&p, CATALOG).unwrap();
    let c = Catalog::load(&p).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    c
}

fn errs(src: &str) -> Vec<Diagnostic> {
    let o = Options { catalog: Some(catalog()), ..Default::default() };
    check_source("t.bas", src, &o).into_iter().filter(|d| d.severity == Severity::Error).collect()
}

fn errs_api(src: &str) -> Vec<Diagnostic> {
    let o = Options { catalog: Some(catalog()), api_reachable: true, ..Default::default() };
    check_source("t.bas", src, &o).into_iter().filter(|d| d.severity == Severity::Error).collect()
}

fn texts(e: &[Diagnostic]) -> Vec<String> {
    e.iter().map(|d| format!("{}@{}: {}", d.code, d.line, d.message)).collect()
}

fn clean(src: &str) {
    let e = errs(src);
    assert!(e.is_empty(), "{:?} should be clean: {:?}", src, texts(&e));
}

#[test]
fn rows_181_to_185_computed_names_compile_clean() {
    clean("order = read(orders, 'O1')\nf = 'amount'\nprint order{f}\norder{f} = 12\nprint order{'customer'}{'name'}\nprint order{'lines'}[1]{'qty'}\n");
    clean("fname = 'customers'\nfor each r in catalog{fname}\n   print r.id\nnext r\nprint join(catalog{fname}..fields, ',')\nprint catalog{fname}..fields..count\n");
    clean("x = read(catalog{'orders'}, 'O1')\nprint x.status\nprint has(catalog{'orders'}, 'O1')\n");
    clean("for i = 1 to 3\n   form{'qty_' : i}.value = i\nnext i\nprint form{'total'}.value\n");
    clean("fname = 'orders'\nprint catalog{fname}{'lines'}..fields..count\n");
}

#[test]
fn a_computed_name_does_not_make_its_variable_unused_or_unassigned() {
    // the variable that holds a name is read: nothing says it is unused or never assigned
    let ds = check_source("t.bas", "order = read(orders, 'O1')\nf = 'amount'\nprint order{f}\nend\n", &Options { catalog: Some(catalog()), ..Default::default() });
    assert!(ds.iter().all(|d| d.severity != Severity::Error && d.code != "B0150"), "{:?}", texts(&ds));
}

#[test]
fn rows_188_and_189_a_sentence_with_names_and_one_with_using_compile_clean() {
    clean("fname = 'orders'\nsort_field = 'odate'\nexecute $'LIST {fname} BY {sort_field}'\n");
    clean("lim = 80\nexecute 'LIST orders WHERE amount > :limit' using limit = lim\n");
    clean("fname = 'orders'\nlim = 80\nexecute $'LIST {fname} WHERE amount > :limit' using limit = lim\n");
    // the same in a program the API can reach: not built-up text
    let src = "subroutine s(a as text) api\n   sort_field = 'odate'\n   execute $'LIST orders BY {sort_field}'\n   return\nend subroutine\n";
    let e = errs_api(src);
    assert!(e.iter().all(|d| d.code != "B0141"), "{:?}", texts(&e));
}

#[test]
fn row_190_a_hole_where_a_value_goes_names_using() {
    for src in [
        "fname = 'orders'\nlim = 5\nexecute $'LIST {fname} WHERE amount > {lim}'\n",
        "lim = 5\nexecute $'LIST orders LIMIT {lim}'\n",
        "s = 'OPEN'\nexecute $'LIST orders WHERE status = \"{s}\"'\n",
        "a = 1\nb = 9\nexecute $'LIST orders WHERE amount BETWEEN {a} AND {b}'\n",
        "s = 'OPEN'\nexecute $'LIST orders WHERE status IN [{s}]'\n",
    ] {
        let e = errs(src);
        let hit = e.iter().find(|d| d.code == "B0256");
        assert!(hit.is_some(), "{:?}: {:?}", src, texts(&e));
        let m = &hit.unwrap().message;
        assert!(m.contains("using") && m.contains("value"), "{}", m);
    }
    // the sentence's own word is not a name either
    let e = errs("v = 'LIST'\nexecute $'{v} orders'\n");
    assert!(e.iter().any(|d| d.code == "B0256" && d.message.contains("word")), "{:?}", texts(&e));
}

#[test]
fn row_191_a_sentence_built_in_a_variable_stays_b0141_and_says_where_to_put_it() {
    let src = "subroutine s(fname as text) api\n   q = $'LIST {fname}'\n   execute q\n   return\nend subroutine\n";
    let e = errs_api(src);
    let d = e.iter().find(|d| d.code == "B0141").unwrap_or_else(|| panic!("no B0141: {:?}", texts(&e)));
    assert_eq!(d.line, 3, "{}", d.message);
    assert!(d.message.contains("directly in execute"), "{}", d.message);
    // and concatenation is still built-up text
    let src = "subroutine s(a as text) api\n   execute 'LIST ' : a\n   return\nend subroutine\n";
    assert!(errs_api(src).iter().any(|d| d.code == "B0141"));
}

#[test]
fn rows_29_30_194_the_places_are_counted_and_each_is_marked() {
    let src = "order = read(orders, 'O1')\nf = 'amount'\nprint order{f}\ng = 'status'\nprint order{g}\nprint order{'status'}\nfname = 'orders'\nexecute $'LIST {fname}'\n";
    // order{f}, order{g} and the {fname} of the sentence; order{'status'} is written out
    let ps = computed::places(src, false);
    assert_eq!(ps.len(), 3, "{:?}", ps.iter().map(|p| p.line).collect::<Vec<_>>());
    assert_eq!(ps.iter().map(|p| p.line).collect::<Vec<_>>(), vec![3, 5, 8]);
    let c = computed::count("t.bas", src, false).unwrap();
    assert_eq!(c.severity, Severity::Info);
    assert!(c.message.contains("3 places checked when the program runs"), "{}", c.message);
    let h = computed::hints("t.bas", src, false);
    assert_eq!(h.len(), 3);
    assert!(h.iter().all(|d| d.severity == Severity::Hint && d.message.contains("checked when the program runs")));
    // nothing computed: nothing said
    assert!(computed::count("t.bas", "print 1\n", false).is_none());
    assert!(computed::hints("t.bas", "c = { a: 1 }\nprint c{'a'}\n", false).is_empty());
    // `check_source` itself says nothing of it: the count is the command line's and the hint the language server's
    let ds = check_source("t.bas", src, &Options::default());
    assert!(ds.iter().all(|d| d.code != "B0257"), "{:?}", texts(&ds));
}

#[test]
fn the_new_codes_are_described() {
    for c in ["B0256", "B0257"] {
        assert!(basic_check::describe::explain(c).is_some(), "{c}");
    }
}
