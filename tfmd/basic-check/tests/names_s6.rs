// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Names stage 6, rows 195-213: formulas read against a catalog (the formulas file, the safe refusals, the typed answers, the
//! names), and the `safe` functions that are not safe.

use basic_check::formula::{self, Env};
use basic_check::{check_source, Catalog, FieldDetail, FileDetail, Options, Project};

fn fd(name: &str, ty: &str) -> FieldDetail {
    FieldDetail { name: name.into(), ty: ty.into(), pos: 1, ..Default::default() }
}

fn catalog() -> Catalog {
    let mut cat = Catalog::default();
    let mut orders = FileDetail { name: "orders".into(), ..Default::default() };
    let mut put = |f: FieldDetail| {
        orders.fields.insert(f.name.to_ascii_lowercase(), f);
    };
    put(fd("odate", "date"));
    put(fd("amount", "number(2)"));
    put(fd("status", "text"));
    put(FieldDetail { refto: Some("customers".into()), ..fd("customer", "ref") });
    put(FieldDetail { list: true, ..fd("tags", "text") });
    for (n, t) in [("product", "text"), ("qty", "integer"), ("price", "number(2)")] {
        put(FieldDetail { list: true, group: Some("lines".into()), ..fd(n, t) });
    }
    orders.groups.insert("lines".into(), ("lines".into(), vec!["product".into(), "qty".into(), "price".into()]));
    let mut customers = FileDetail { name: "customers".into(), ..Default::default() };
    customers.fields.insert("name".into(), fd("name", "text"));
    customers.fields.insert("vat_rate".into(), fd("vat_rate", "number(2)"));
    cat.files.insert("orders".into(), orders.fields.keys().cloned().collect());
    cat.files.insert("customers".into(), customers.fields.keys().cloned().collect());
    cat.detail.insert("orders".into(), orders);
    cat.detail.insert("customers".into(), customers);
    cat
}

fn opts() -> Options {
    Options { catalog: Some(catalog()), project: Project::new(None), ..Default::default() }
}

/// The findings of a formulas text read as the file `orders`.
fn findings(src: &str) -> Vec<(u32, String, String)> {
    formula::check_file("formulas/orders.bas", "orders", src, &opts()).into_iter().map(|d| (d.line, d.code.to_string(), d.message)).collect()
}

fn one(body: &str, ty: &str) -> Vec<(u32, String, String)> {
    findings(&format!("formula f as {}\n{}\nend formula\n", ty, body))
}

fn safe_words(m: &str) -> bool {
    let l = m.to_ascii_lowercase();
    l.contains("safe") || l.contains("side effect") || l.contains("not allowed") || l.contains("may not")
}

#[test]
fn rows_195_to_200_a_good_formulas_file_is_clean() {
    let src = "// the formulas of orders\n\nformula lines.cost as number(2)\n   return qty * price\nend formula\n\nformula order_total as number(2)\n   subtotal = sum(lines.cost)\n   tax = round(subtotal * customer.vat_rate, 2)\n   return subtotal + tax\nend formula\n\nformula size as text\n   begin case\n      case amount >= 100\n         return 'medium'\n      case else\n         return 'small'\n   end case\nend formula\n\nformula heavy_lines as integer\n   n = 0\n   for each line in lines\n      if line.qty > 3 then n += 1\n   next line\n   return n\nend formula\n\nformula big_rows as integer\n   return count(line in lines where line.qty > 3)\nend formula\n\nformula has_pen as boolean\n   return any(line.product = 'pen' for line in lines)\nend formula\n\nformula due_date as date\n   return odate..add_days(30)\nend formula\n\nformula label as text\n   return '#' : id : ' ' : join(tags, ', ')\nend formula\n\nformula first_product as text\n   return first(lines).product\nend formula\n\nformula n_lines as integer\n   return lines..count\nend formula\n\nformula top as number(2)\n   return max(lines.price)\nend formula\n";
    assert_eq!(findings(src), vec![], "a formulas file written the way the language reads");
}

#[test]
fn row_197_a_one_line_formula_is_just_the_expression_and_a_body_ends_in_return() {
    let cat = catalog();
    let env = Env { cat: &cat, file: "orders", row_group: None, safe: &[], name: "x", ty: "number(2)", id_name: "id", trust_calls: false };
    let t = formula::check(&env, "amount * 2", &Options::default()).expect("an expression is a formula");
    assert!(t.source.contains("return cf_amount * 2"), "{}", t.source);
    let t = formula::check(&env, "s = amount * 2\nreturn s + 1", &Options::default()).expect("a body");
    assert!(t.source.contains("s = cf_amount * 2"), "{}", t.source);
    assert_eq!(t.params.len(), 1);
}

#[test]
fn rows_202_203_every_unsafe_thing_is_refused_with_the_safe_words_on_its_line() {
    for (body, what) in [
        ("   print 'x'\n   return 1", "print"),
        ("   o = read(orders, 'O1')\n   return 1", "read"),
        ("   write o to 'A'\n   return 1", "write"),
        ("   delete orders, 'A'\n   return 1", "delete"),
        ("   transaction\n   return 1", "transaction"),
        ("   begin transaction\n   return 1", "begin transaction"),
        ("   call helper(1)\n   return 1", "call"),
        ("   execute 'LIST orders'\n   return 1", "execute"),
        ("   os_execute('ls')\n   return 1", "os_execute"),
        ("   input x\n   return 1", "input"),
        ("   stop\n   return 1", "stop"),
        ("   x = rnd(5)\n   return x", "rnd"),
        ("   x = env('HOME')\n   return 1", "env"),
        ("   loop\n      x = 1\n   repeat\n   return 1", "loop"),
        ("   amount = 5\n   return 1", "assign to a field"),
    ] {
        let f = one(body, "integer");
        // the unsafe statement is the first of the body: line 2 of the file (line 1 is the header)
        let bad = f.iter().find(|(l, _, _)| *l == 2).unwrap_or_else(|| panic!("{}: no finding on its line: {:?}", what, f));
        assert!(safe_words(&bad.2), "{}: {}", what, bad.2);
        assert!(f.iter().all(|(_, c, _)| c != "B0271"), "{}: a refused statement word is not also an unknown field: {:?}", what, f);
    }
    // the answer is `return`, never @ans; a formula with no return names `return`
    let f = one("   @ans = 1", "integer");
    assert!(f.iter().any(|(_, _, m)| m.contains("return")), "{:?}", f);
    let f = one("   n = 1", "integer");
    assert!(f.iter().any(|(_, _, m)| m.contains("`return`")), "{:?}", f);
}

#[test]
fn row_204_let_is_b0001_as_in_a_program() {
    let f = one("   let x = 5\n   return x", "integer");
    assert!(f.iter().any(|(l, c, _)| *l == 2 && c == "B0001"), "{:?}", f);
}

#[test]
fn rows_205_to_208_a_groups_values_where_one_is_needed() {
    let f = one("   return lines.qty * lines.price", "number(2)");
    assert!(f.iter().any(|(_, _, m)| m.contains("sum") && m.contains("first") && m.contains("row")), "{:?}", f);
    let f = one("   if lines.qty > 5 then return 1\n   return 0", "integer");
    assert!(f.iter().any(|(_, _, m)| m.contains("any") && m.contains("every")), "{:?}", f);
    let f = one("   if tags = 'red' then return 1\n   return 0", "integer");
    assert!(f.iter().any(|(_, _, m)| m.contains("any") && m.contains("every")), "{:?}", f);
    let f = one("   return count(any(line in lines where line.qty > 1))", "integer");
    assert!(f.iter().any(|(_, _, m)| m.contains("`for`")), "{:?}", f);
    let f = one("   return odate.year", "integer");
    assert!(f.iter().any(|(_, _, m)| m.contains("..year")), "{:?}", f);
}

#[test]
fn rows_209_to_211_the_answer_fits_its_type_and_the_names_are_fields() {
    let f = one("   return amount + odate", "number(2)");
    assert!(f.iter().any(|(_, c, m)| c == "B0272" && m.contains("date")), "{:?}", f);
    let f = one("   return 'abc'", "integer");
    assert!(f.iter().any(|(_, c, m)| c == "B0272" && m.contains("text") && m.contains("integer")), "{:?}", f);
    let f = one("   return amout * 2", "number(2)");
    assert!(f.iter().any(|(_, c, m)| c == "B0271" && m.contains("amount")), "{:?}", f);
    let f = one("   return order.amount", "number(2)");
    assert!(f.iter().any(|(_, c, m)| c == "B0271" && m.contains("amount")), "{:?}", f);
}

#[test]
fn row_213_computed_names_are_refused() {
    let f = one("   n = catalog{'orders'}..fields..count\n   return n", "integer");
    assert!(f.iter().any(|(_, _, m)| m.contains("computed") && (m.contains("not allowed") || m.contains("may not"))), "{:?}", f);
}

#[test]
fn row_223_a_name_of_its_own_that_repeats_a_field_names_both() {
    let f = findings("formula taxed as number(2)\n   amount = amount * 2\n   return amount\nend formula\n");
    assert!(f.iter().any(|(_, _, m)| m.contains("amount") && m.contains("taxed")), "{:?}", f);
}

#[test]
fn rows_201_212_a_safe_function_is_called_by_use_and_a_function_that_is_not_safe_is_refused() {
    let dir = std::env::temp_dir().join(format!("tfmd-s6-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("programs")).unwrap();
    std::fs::write(dir.join("programs/formulas.bas"), "safe function fee_for(n) as number\n   if n > 10 then return 0\n   return 2.5\nend function\n\nfunction cost_of(n)\n   return n * 3\nend function\n").unwrap();
    let o = Options { catalog: Some(catalog()), project: Project::new(Some(dir.clone())), ..Default::default() };
    let good = formula::check_file("f", "orders", "use formulas\n\nformula quote as number(2)\n   return amount + fee_for(count(lines))\nend formula\n", &o);
    assert!(good.is_empty(), "{:?}", good.iter().map(|d| d.message.clone()).collect::<Vec<_>>());
    // a function of the module that is not safe
    let bad = formula::check_file("f", "orders", "use formulas\n\nformula quote as number(2)\n   return amount + cost_of(1)\nend formula\n", &o);
    assert!(bad.iter().any(|d| d.message.contains("safe")), "{:?}", bad.iter().map(|d| d.message.clone()).collect::<Vec<_>>());
    // not used: not callable
    let bad = formula::check_file("f", "orders", "formula quote as number(2)\n   return amount + fee_for(1)\nend formula\n", &o);
    assert!(bad.iter().any(|d| d.message.contains("safe")), "{:?}", bad.iter().map(|d| d.message.clone()).collect::<Vec<_>>());
    // a safe function that reads a record, writes or prints names `safe`
    let m = check_source("m.bas", "safe function fee(n)\n   o = read(orders, 'A')\n   return 1\nend function\n", &Options::default());
    assert!(m.iter().any(|d| d.code == "B0274" && d.message.contains("safe")), "{:?}", m.iter().map(|d| (d.code, d.message.clone())).collect::<Vec<_>>());
    let m = check_source("m.bas", "safe function fee(n)\n   print n\n   return 1\nend function\n", &Options::default());
    assert!(m.iter().any(|d| d.code == "B0274"), "{:?}", m);
    // `round` of its argument is accepted
    let m = check_source("m.bas", "safe function fee(n)\n   return round(n * 1.1, 2)\nend function\n", &Options::default());
    assert!(!m.iter().any(|d| d.code == "B0274"), "{:?}", m);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn row_225_assigning_a_computed_member_is_a_compile_error_naming_computed() {
    let mut cat = catalog();
    let det = cat.detail.get_mut("orders").unwrap();
    det.fields.insert("order_total".into(), FieldDetail { computed: true, pos: 0, ..fd("order_total", "number(2)") });
    det.fields.insert("cost".into(), FieldDetail { computed: true, pos: 0, list: true, group: Some("lines".into()), ..fd("cost", "number(2)") });
    let o = Options { catalog: Some(cat), ..Default::default() };
    let d = check_source("t.bas", "order = read(orders, 'O1')\norder.order_total = 5\n", &o);
    assert!(d.iter().any(|x| x.message.contains("computed") && x.severity == basic_syntax::codes::Severity::Error), "{:?}", d.iter().map(|x| x.message.clone()).collect::<Vec<_>>());
    let d = check_source("t.bas", "order = read(orders, 'O1')\nprint order.order_total\nprint order.amount\n", &o);
    assert!(!d.iter().any(|x| x.severity == basic_syntax::codes::Severity::Error), "{:?}", d.iter().map(|x| x.message.clone()).collect::<Vec<_>>());
}

#[test]
fn a_ref_path_follows_at_most_formula_ref_hops_refs() {
    // the limit is a row of the registry
    assert_eq!(formula::REF_HOPS, limits::FORMULA_REF_HOPS);
    let mut cat = catalog();
    // customers.region -> regions (a chain of refs longer than the limit)
    let mut prev = "customers".to_string();
    let mut names = vec![];
    for i in 0..(limits::FORMULA_REF_HOPS + 2) {
        let next = format!("r{}", i);
        let mut d = FileDetail { name: next.clone(), ..Default::default() };
        d.fields.insert("name".into(), fd("name", "text"));
        cat.detail.insert(next.clone(), d);
        cat.files.insert(next.clone(), Default::default());
        let link = FieldDetail { refto: Some(next.clone()), ..fd("up", "ref") };
        cat.detail.get_mut(&prev).unwrap().fields.insert("up".into(), link);
        names.push(next.clone());
        prev = next;
    }
    let path = format!("customer{}.name", ".up".repeat(limits::FORMULA_REF_HOPS + 1));
    let env = Env { cat: &cat, file: "orders", row_group: None, safe: &[], name: "x", ty: "text", id_name: "id", trust_calls: false };
    let err = formula::translate(&env, &path).expect_err("a path past the limit");
    assert!(err.iter().any(|p| p.message.contains("formula_ref_hops")), "{:?}", err);
    let ok = formula::translate(&env, &format!("customer{}.name", ".up".repeat(limits::FORMULA_REF_HOPS - 1)));
    assert!(ok.is_ok(), "{:?}", ok.err());
}

// ---------------------------------------------------------------- fix round 1 (30 Nov 2026)

fn one_line(text: &str) -> Result<formula::Translated, Vec<(String, String)>> {
    let cat = catalog();
    let env = Env { cat: &cat, file: "orders", row_group: None, safe: &[], name: "x", ty: "boolean", id_name: "id", trust_calls: false };
    formula::check(&env, text, &Options::default()).map_err(|ps| ps.into_iter().map(|p| (p.code.to_string(), p.message)).collect())
}

#[test]
fn row_200_131_the_quantifier_prefix_is_the_one_reading_of_a_comparison_on_a_list_or_a_column() {
    for ok in ["any lines.qty > 5", "every lines.qty > 0", "no lines.price < 1", "any tags = 'red'", "return any tags = 'red'", "any(line.qty > 5 for line in lines)", "every(line.qty > 0 for line in lines)"] {
        assert!(one_line(ok).is_ok(), "{}: {:?}", ok, one_line(ok).err());
    }
    // the bare comparisons stay refused, naming `any`
    for bad in ["lines.qty > 5", "tags = 'red'"] {
        let e = one_line(bad).expect_err(bad);
        assert!(e.iter().any(|(_, m)| m.contains("any")), "{}: {:?}", bad, e);
    }
}

#[test]
fn row_197_a_one_line_formula_is_an_expression_so_an_equals_sign_is_a_comparison() {
    // `tags = 'red'` as a whole one-line formula is a comparison - of a list, so it is refused naming `any` - not an assignment
    let e = one_line("tags = 'red'").expect_err("a comparison of a list");
    assert!(e.iter().any(|(_, m)| m.contains("any") && m.contains("every")), "{:?}", e);
    assert!(!e.iter().any(|(_, m)| m.contains("assign")), "{:?}", e);
    // over a scalar it is a plain comparison
    assert!(one_line("status = 'OPEN'").is_ok(), "{:?}", one_line("status = 'OPEN'").err());
    assert!(one_line("amount = 5").is_ok());
    // a body with several lines keeps its statements
    let e = one_line("amount = 5\nreturn amount").expect_err("an assignment to a field");
    assert!(e.iter().any(|(_, m)| m.contains("assign")), "{:?}", e);
}

#[test]
fn row_200_first_is_the_first_row_of_a_group_and_its_member_read() {
    let t = one_line("first(lines).product = 'pen'").expect("first(...).member");
    // (the member is read from the column, and an empty group gives an empty value: no element 1 is asked for then)
    assert!(t.source.contains("(if count(cfl_lines.product) > 0 then cfl_lines.product[1] else '')"), "{}", t.source);
    let t = one_line("last(lines).product = 'pen'").expect("last(...).member");
    assert!(t.source.contains("cfl_lines.product[count(cfl_lines.product)]"), "{}", t.source);
    // the parameter that holds a group is named so that the checker reads `[1]` as a position (not the removed substring)
    let t = one_line("first(tags) = 'red'").expect("first of a list field");
    assert!(t.source.contains("cfl_tags[1]"), "{}", t.source);
    let t = one_line("first(lines.price) > 1").expect("first of a column");
    assert!(t.source.contains("cfl_lines.price[1]"), "{}", t.source);
}

#[test]
fn rows_8_to_10_of_the_fix_round_a_bare_end_a_field_assigned_and_a_file_nobody_described() {
    // a block closed with a bare `end`: refused on its line naming `end formula`; the next block is still read
    let f = findings("formula badend as integer\n   return 1\nend\n\nformula bad1 as number(2)\n   amount = 5\n   return amount\nend formula\n");
    assert!(f.iter().any(|(l, c, m)| *l == 3 && c == "B0240" && m.contains("end formula")), "{:?}", f);
    // a formula that assigns a field: an error on its line, with the safe words
    assert!(f.iter().any(|(l, _, m)| *l == 6 && safe_words(m) && m.contains("amount")), "{:?}", f);
    // a formulas file named for no described file
    let g = formula::check_file("formulas/nosuch.bas", "nosuch", "formula x as integer\n   return 1\nend formula\n", &opts());
    assert!(g.iter().any(|d| d.code == "B0273" && d.severity == basic_syntax::codes::Severity::Error && d.message.contains("nosuch")), "{:?}", g.iter().map(|d| d.message.clone()).collect::<Vec<_>>());
    // (with no catalog at all nothing is known of any file: nothing is said)
    let none = formula::check_file("formulas/nosuch.bas", "nosuch", "formula x as integer\n   return 1\nend formula\n", &Options::default());
    assert!(none.is_empty(), "{:?}", none.iter().map(|d| d.message.clone()).collect::<Vec<_>>());
}

#[test]
fn row_212_a_program_that_calls_a_safe_function_that_is_not_safe_is_told_so() {
    let dir = std::env::temp_dir().join(format!("tfmd-s6b-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("programs")).unwrap();
    std::fs::write(dir.join("programs/safebad.bas"), "safe function bad_fee(n) as number\n   o = read(orders, 'O1')\n   return 1\nend function\n").unwrap();
    std::fs::write(dir.join("programs/safeok.bas"), "safe function ok_fee(n) as number\n   return n * 2\nend function\n").unwrap();
    let o = Options { catalog: Some(catalog()), project: Project::new(Some(dir.clone())), path: Some(dir.join("programs/p.bas")), ..Default::default() };
    let d = check_source("p.bas", "use safebad\nprint bad_fee(1)\n", &o);
    let e: Vec<_> = d.iter().filter(|x| x.severity == basic_syntax::codes::Severity::Error).collect();
    assert!(e.iter().any(|x| x.line == 2 && x.message.contains("safe")), "{:?}", d.iter().map(|x| (x.line, x.code, x.message.clone())).collect::<Vec<_>>());
    // a module that is safe, and a program that uses the bad module without calling it, are not told
    let d = check_source("p.bas", "use safeok\nprint ok_fee(1)\n", &o);
    assert!(!d.iter().any(|x| x.code == "B0274"), "{:?}", d.iter().map(|x| (x.line, x.code, x.message.clone())).collect::<Vec<_>>());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn decision_10_a_formula_never_reads_a_sensitive_or_encrypted_field_and_says_so() {
    let mut cat = catalog();
    cat.detail.get_mut("orders").unwrap().fields.get_mut("status").unwrap().protected = Some("sensitive".into());
    cat.detail.get_mut("customers").unwrap().fields.get_mut("name").unwrap().protected = Some("encrypted".into());
    let env = Env { cat: &cat, file: "orders", row_group: None, safe: &[], name: "x", ty: "text", id_name: "id", trust_calls: false };
    let words = |ps: &[formula::Problem], field: &str, why: &str| ps.iter().any(|p| p.message.contains(field) && p.message.contains(why) && safe_words(&p.message));
    let e = formula::translate(&env, "status").expect_err("an own field that is sensitive");
    assert!(words(&e, "status", "sensitive"), "{:?}", e);
    let e = formula::translate(&env, "customer.name").expect_err("a ref to an encrypted field");
    assert!(words(&e, "name", "encrypted"), "{:?}", e);
    // a whole sensitive file behind a ref
    let mut cat2 = catalog();
    cat2.detail.get_mut("customers").unwrap().sensitive = true;
    let env2 = Env { cat: &cat2, file: "orders", row_group: None, safe: &[], name: "x", ty: "number(2)", id_name: "id", trust_calls: false };
    let e = formula::translate(&env2, "customer.vat_rate").expect_err("a ref into a sensitive file");
    assert!(words(&e, "customers", "sensitive"), "{:?}", e);
    // a saved formula is only translated again: what became protected since is the run's to say (an Invalid value, not an empty one)
    let env3 = Env { trust_calls: true, ..Env { cat: &cat, file: "orders", row_group: None, safe: &[], name: "x", ty: "text", id_name: "id", trust_calls: false } };
    assert!(formula::translate(&env3, "customer.name").is_ok());
}

#[test]
fn row_225_a_project_that_declares_a_computed_field_makes_assigning_it_a_compile_error() {
    let dir = std::env::temp_dir().join(format!("tfmd-s6c-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("files")).unwrap();
    std::fs::write(dir.join("files/quotes.file.json"), "{\"tfmd\":1,\"fields\":[{\"name\":\"qty\",\"type\":\"integer\"},{\"name\":\"price\",\"type\":\"number(2)\"}],\"groups\":[],\"computed\":[{\"name\":\"cost\",\"type\":\"number(2)\"}]}").unwrap();
    let mut cat = basic_check::Catalog::default();
    assert!(cat.declare_project(&dir));
    let d = &cat.detail["quotes"];
    assert!(d.fields["cost"].computed && !d.fields["qty"].computed);
    let o = Options { catalog: Some(cat), ..Default::default() };
    let ds = check_source("t.bas", "q = read(quotes, 'Q1')\nq.cost = 5\n", &o);
    assert!(ds.iter().any(|x| x.line == 2 && x.message.contains("computed") && x.severity == basic_syntax::codes::Severity::Error), "{:?}", ds.iter().map(|x| (x.line, x.message.clone())).collect::<Vec<_>>());
    let _ = std::fs::remove_dir_all(&dir);
}
