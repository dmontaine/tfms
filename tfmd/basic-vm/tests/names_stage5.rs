// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! Names stage 5 at run time: names computed while a program runs.  `order{f}` (read and assign), paths
//! (`order{'lines'}[2]{'qty'}`), `catalog{fname}` (`read`, `for each`, `..fields`), `form{...}`, the run-time codes
//! `name.invalid` / `file.unknown` / `field.unknown`, the grant refusal, the untyped dot, and `execute` with names and `using`.
//! The programs are in the NEW language and are compiled as they are written.

mod common;
use basic_compile::{compile, CompileOptions, Deployment};
use basic_vm::harness::*;
use basic_vm::*;
use common::*;
use std::sync::{Arc, Mutex};

fn db() -> MemDb {
    let mut cat = SimpleCatalog::default();
    let f = |n: &str, t: FieldType, c: bool| FieldInfo { name: n.into(), ty: t, checked: c };
    let sh = |list: bool, group: Option<&str>, refto: Option<&str>| FieldShape { list, group: group.map(String::from), refto: refto.map(String::from) };
    cat.add_shaped(
        "customers",
        vec![f("name", FieldType::Text, false), f("country", FieldType::Text, false), f("vat_rate", FieldType::Number { scale: 2 }, false)],
        vec![sh(false, None, None), sh(false, None, None), sh(false, None, None)],
    );
    cat.add_shaped(
        "orders",
        vec![
            f("odate", FieldType::Date, false),
            f("amount", FieldType::Number { scale: 2 }, true),
            f("status", FieldType::Text, false),
            f("customer", FieldType::Text, false),
            f("product", FieldType::Text, false),
            f("qty", FieldType::Text, false),
            f("price", FieldType::Number { scale: 2 }, false),
            f("tags", FieldType::Text, false),
        ],
        vec![
            sh(false, None, None),
            sh(false, None, None),
            sh(false, None, None),
            sh(false, None, Some("customers")),
            sh(true, Some("lines"), None),
            sh(true, Some("lines"), None),
            sh(true, Some("lines"), None),
            sh(true, None, None),
        ],
    );
    MemDb::new(cat)
}

fn ks(d: &MemDb, name: &str) -> u32 {
    d.catalog.file(name).unwrap().keyspace
}

fn put(d: &MemDb, name: &str, id: &str, rec: &str) {
    let mut s = d.session();
    s.write(ks(d, name), id.as_bytes(), rec.as_bytes()).unwrap();
}

const FM: char = '\u{1d}';
const VM: char = '\u{1e}';

fn seeded() -> MemDb {
    let d = db();
    put(&d, "customers", "C1", &format!("Acme{FM}DE{FM}19.00"));
    put(&d, "customers", "C2", &format!("Beta{FM}FR{FM}20.00"));
    put(&d, "orders", "O1", &format!("20261101{FM}100.00{FM}OPEN{FM}C1{FM}pen{VM}ink{FM}2{VM}5{FM}1.50{VM}4.00{FM}red{VM}blue"));
    put(&d, "orders", "O2", &format!("20261115{FM}250.50{FM}SHIPPED{FM}C2{FM}pad{FM}10{FM}2.00{FM}blue"));
    d
}

struct Only(Vec<&'static str>);
impl Access for Only {
    fn allow(&self, file: &str, _need: Need) -> Result<(), String> {
        if self.0.iter().any(|f| f.eq_ignore_ascii_case(file)) {
            Ok(())
        } else {
            Err(format!("the grant does not name {}", file))
        }
    }
}

fn go_with(src: &str, d: &MemDb, access: Option<Arc<dyn Access>>, exec: Option<Box<dyn Executor>>) -> Run {
    let prog = match compile("t.bas", src, &CompileOptions::default()) {
        Ok(c) => Arc::new(c.program),
        Err(ds) => panic!("compile failed:\n{}", ds.iter().map(|x| x.text()).collect::<Vec<_>>().join("\n")),
    };
    let mut vm = Vm::new(cfg(), Arc::new(Deployment::new()), prog, vec![]);
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    vm.set_input(Box::new(Scripted::new(&[])));
    vm.set_db(d.context());
    if let Some(a) = access {
        vm.set_access(a);
    }
    if let Some(e) = exec {
        vm.set_executor(e);
    }
    let result = vm.run();
    Run { result, out: buf.text(), vm }
}

fn ok(src: &str, d: &MemDb) -> String {
    let r = go_with(src, d, None, None);
    match r.result {
        Ok(Outcome::Finished) => r.out,
        o => panic!("{:?} (output {:?})", o, r.out),
    }
}

fn code(src: &str, d: &MemDb) -> RunError {
    let r = go_with(src, d, None, None);
    match r.result {
        Err(e) => e,
        o => panic!("expected an error, got {:?} (output {:?})", o, r.out),
    }
}

// ---------------------------------------------------------------- rows 181-182: order{f}

#[test]
fn row_181_a_field_by_computed_name_is_read_ignoring_case() {
    let d = seeded();
    assert_eq!(ok("order = read(orders, 'O1')\nf = 'amount'\nprint order{f}\nf = 'STATUS'\nprint order{f}\nprint order{'Id'}\n", &d), "100.00\nOPEN\nO1\n");
}

#[test]
fn row_181_a_field_by_computed_name_is_assigned_and_type_checked_like_the_written_one() {
    let d = seeded();
    // the same value through the written name and the computed one
    let src = "order = read(orders, 'O1')\nf = 'status'\norder{f} = 'PAID'\nprint order.status\nwrite order\nprint read(orders, 'O1').status\n";
    assert_eq!(ok(src, &d), "PAID\nPAID\n");
    // a wrong value for a typed field stops at the write in both forms: `record.invalid` naming the field
    let written = code("order = read(orders, 'O2')\norder.amount = 'abc'\nwrite order\n", &d);
    let computed = code("order = read(orders, 'O2')\nf = 'AMOUNT'\norder{f} = 'abc'\nwrite order\n", &d);
    assert_eq!(written.code, "record.invalid");
    assert_eq!(computed.code, written.code);
}

#[test]
fn row_181_a_computed_list_field_and_a_ref_are_read_as_the_written_ones() {
    let d = seeded();
    let src = "order = read(orders, 'O1')\nf = 'tags'\nprint join(order{f}, ',')\nf = 'customer'\nprint order{f}.name\n";
    assert_eq!(ok(src, &d), "red,blue\nAcme\n");
}

#[test]
fn row_182_a_path_is_read_and_assigned() {
    let d = seeded();
    let src = "order = read(orders, 'O1')\nprint order{'lines'}[2]{'qty'}\nprint order{'customer'}{'name'}\nprint order{'LINES'}[1]{'product'}\n";
    assert_eq!(ok(src, &d), "5\nAcme\npen\n");
    let src = "order = read(orders, 'O1')\norder{'lines'}[2]{'qty'} = 9\nprint order.lines[2].qty\nprint order.lines[1].qty\nprint order.lines..count\n";
    assert_eq!(ok(src, &d), "9\n2\n2\n");
}

#[test]
fn row_182_a_plain_collections_braces_are_unchanged() {
    let d = seeded();
    let src = "cfg = { size: 3, tags: ['a', 'b'] }\nk = 'size'\nprint cfg{k}\ncfg{k} = 4\nprint cfg.size\nprint cfg{'tags'}[2]\n";
    assert_eq!(ok(src, &d), "3\n4\nb\n");
    // (a position in a list is `[2]`, never `{2}`: `cfg{'tags', 2}` stops the run, names s2c row 12)
    let r = go_with("cfg = { tags: ['a', 'b'] }\nprint cfg{'tags', 2}\n", &d, None, None);
    assert_eq!(r.result.unwrap_err().code, "value.wrong_kind");
}

// ---------------------------------------------------------------- rows 183-184: catalog{fname}

#[test]
fn row_183_a_file_by_computed_name_for_read_and_for_each() {
    let d = seeded();
    let src = "fname = 'orders'\nr = read(catalog{fname}, 'O2')\nprint r.status\nfor each o in catalog{fname}\n   print o.id\nnext o\nprint has(catalog{'ORDERS'}, 'O1')\n";
    assert_eq!(ok(src, &d), "SHIPPED\nO1\nO2\n1\n");
}

#[test]
fn row_183_where_and_by_work_over_a_file_by_computed_name() {
    let d = seeded();
    let src = "fname = 'orders'\nfor each o in catalog{fname} where o.amount > 120 by o.id desc\n   print o.id\nnext o\n";
    assert_eq!(ok(src, &d), "O2\n");
}

#[test]
fn row_184_the_fields_of_a_file_by_computed_name() {
    let d = seeded();
    let src = "fname = 'customers'\nprint join(catalog{fname}..fields, ',')\nprint catalog{fname}..fields..count\n";
    assert_eq!(ok(src, &d), "name,country,vat_rate\n3\n");
    // a group is one name, and its members are listed by the group
    let src = "fname = 'orders'\nprint join(catalog{fname}..fields, ',')\nprint join(catalog{fname}{'lines'}..fields, ',')\nprint fields(catalog{fname})..count\n";
    assert_eq!(ok(src, &d), "odate,amount,status,customer,lines,tags\nproduct,qty,price\n6\n");
    // a file is a value
    let src = "f = catalog{'customers'}\nprint f..fields..count\n";
    assert_eq!(ok(src, &d), "3\n");
}

// ---------------------------------------------------------------- row 185: form{...}

#[test]
fn row_185_a_form_control_compiles_anywhere_and_is_checked_when_it_runs() {
    let d = seeded();
    let e = code("for i = 1 to 3\n   form{'qty_' : i}.value = i\nnext i\n", &d);
    assert_eq!(e.code, "form.unavailable", "{}", e.message);
    let e = code("x = form{'qty_' : 1}.value\n", &d);
    assert_eq!(e.code, "form.unavailable");
    // a name that is no name stops first
    let e = code("x = form{'qty 1'}.value\n", &d);
    assert_eq!(e.code, "name.invalid");
}

// ---------------------------------------------------------------- row 186: the run-time codes

#[test]
fn row_186_name_invalid_for_a_bad_spelling() {
    let d = seeded();
    for bad in ["'am ount'", "''", "'a.b'", "'a-b'", "'a;drop'"] {
        let e = code(&format!("order = read(orders, 'O1')\nf = {bad}\nx = order{{f}}\n"), &d);
        assert_eq!(e.code, "name.invalid", "{bad}: {}", e.message);
        let e = code(&format!("order = read(orders, 'O1')\nf = {bad}\norder{{f}} = 1\n"), &d);
        assert_eq!(e.code, "name.invalid", "{bad} (assigned)");
        let e = code(&format!("f = {bad}\nx = read(catalog{{f}}, 'O1')\n"), &d);
        assert_eq!(e.code, "name.invalid", "{bad} (file)");
    }
}

#[test]
fn row_186_file_unknown_names_the_nearest_file() {
    let d = seeded();
    let e = code("f = 'ordrs'\nx = read(catalog{f}, 'O1')\n", &d);
    assert_eq!(e.code, "file.unknown");
    assert!(e.message.contains("orders"), "{}", e.message);
    let e = code("f = 'nothing'\nfor each r in catalog{f}\n   print r.id\nnext r\n", &d);
    assert_eq!(e.code, "file.unknown");
    let e = code("f = 'ordrs'\nx = catalog{f}\n", &d);
    assert_eq!(e.code, "file.unknown");
}

#[test]
fn row_186_field_unknown_names_the_nearest_field() {
    let d = seeded();
    let e = code("order = read(orders, 'O1')\nf = 'amout'\nx = order{f}\n", &d);
    assert_eq!(e.code, "field.unknown");
    assert!(e.message.contains("amount"), "{}", e.message);
    let e = code("order = read(orders, 'O1')\nf = 'amout'\norder{f} = 1\n", &d);
    assert_eq!(e.code, "field.unknown");
    assert!(e.message.contains("amount"), "{}", e.message);
    // a group and a column that are not there
    let e = code("order = read(orders, 'O1')\nx = order{'lines'}[1]{'qtty'}\n", &d);
    assert_eq!(e.code, "collection.no_element");
    let e = code("g = catalog{'orders'}{'linez'}\n", &d);
    assert_eq!(e.code, "field.unknown");
    assert!(e.message.contains("lines"), "{}", e.message);
}

#[test]
fn row_186_all_three_reach_a_bare_catch_as_registry_codes() {
    let d = seeded();
    let src = "order = read(orders, 'O1')\nfor each w in ['am ount', 'amout']\n   try\n      x = order{w}\n   catch as err\n      print err.code\n   end try\nnext w\n\
               try\n   x = read(catalog{'nope'}, 'O1')\ncatch as err\n   print err.code\nend try\n";
    assert_eq!(ok(src, &d), "name.invalid\nfield.unknown\nfile.unknown\n");
    // and by name
    let src = "try\n   x = catalog{'nope'}\ncatch 'file.unknown' as err\n   print 'caught ' : err.code\nend try\n";
    assert_eq!(ok(src, &d), "caught file.unknown\n");
}

// ---------------------------------------------------------------- row 187: the grant

#[test]
fn row_187_a_file_outside_a_narrowing_grant_is_permission_denied_with_the_reason_grant() {
    let d = seeded();
    let src = "f = 'customers'\ntry\n   x = read(catalog{f}, 'C1')\ncatch as err\n   print err.code\nend try\nprint read(catalog{'orders'}, 'O1').id\n";
    let r = go_with(src, &d, Some(Arc::new(Only(vec!["orders"]))), None);
    assert!(matches!(r.result, Ok(Outcome::Finished)), "{:?}", r.result);
    assert_eq!(r.out, "permission.denied\nO1\n");
    let r = go_with("x = catalog{'customers'}\n", &d, Some(Arc::new(Only(vec!["orders"]))), None);
    let e = r.result.unwrap_err();
    assert_eq!(e.code, "permission.denied");
    assert!(e.data.contains("grant"), "{}", e.data);
}

// ---------------------------------------------------------------- row 193: the untyped dot

#[test]
fn row_193_an_untyped_dot_in_a_function_is_checked_when_it_runs() {
    let d = seeded();
    let src = "o = read(orders, 'O1')\nprint amt(o)\nfunction amt(o) as number\n   return o.amout\nend function\n";
    let e = code(src, &d);
    assert_eq!(e.code, "field.unknown");
    assert!(e.message.contains("amount"), "{}", e.message);
    let src = "o = read(orders, 'O1')\nprint amt(o)\nfunction amt(o) as number\n   return o.amount\nend function\n";
    assert_eq!(ok(src, &d), "100\n");
}

#[test]
fn the_example_of_docs_basic_md_runs() {
    let d = seeded();
    let src = "order = read(orders, 'O1')\nf = 'status'\norder{f} = 'PAID'\nfor each field_name in catalog{'customers'}..fields\n   print field_name\nnext field_name\n\
               print order.status\nlim = 80\nexecute 'LIST orders WHERE amount > :limit' using limit = lim\n";
    let (r, log) = spy(src, &d);
    assert!(matches!(r.result, Ok(Outcome::Finished)), "{:?}", r.result);
    assert_eq!(r.out, "name\ncountry\nvat_rate\nPAID\ndone\n");
    assert_eq!(log[0].2, vec![("limit".to_string(), "80".to_string())]);
}

#[test]
fn a_computed_name_on_a_value_that_holds_no_fields_is_wrong_kind_not_a_crash() {
    let d = seeded();
    assert_eq!(code("x = 5\nf = 'a'\ny = x{f}\n", &d).code, "sys.collection.not_a_collection");
    // a file with no described fields is positional
    let mut cat = SimpleCatalog::default();
    cat.add("scratch", vec![]);
    let plain = MemDb::new(cat);
    let e = code("r = new(scratch)\nf = 'a'\ny = r{f}\n", &plain);
    assert_eq!(e.code, "field.unknown");
    assert!(e.message.contains("position"), "{}", e.message);
}

#[test]
fn row_193_the_untyped_dot_keeps_the_fields_form_and_scale() {
    let d = seeded();
    let src = "o = read(orders, 'O1')\nprint o.amount\nprint amt_ok(o)\nprint odate_of(o)\nprint amt_ok(o) + 1\nprint line_price(o)\nf = 'amount'\nprint o{f}\nprint pick(o, 'amount')\nprint pick(o, 'odate')\n\
               function amt_ok(o)\n   return o.amount\nend function\nfunction odate_of(o)\n   return o.odate\nend function\nfunction line_price(o)\n   return o.lines[1].price\nend function\nfunction pick(o, n)\n   return o{n}\nend function\n";
    let typed = ok("o = read(orders, 'O1')\nprint o.amount\nprint o.odate\nprint o.lines[1].price\n", &d);
    let out = ok(src, &d);
    let lines: Vec<&str> = out.lines().collect();
    let t: Vec<&str> = typed.lines().collect();
    assert_eq!(lines[0], "100.00");
    assert_eq!(lines[1], t[0], "{out}");
    assert_eq!(lines[2], t[1], "{out}");
    assert_eq!(lines[3], ok("o = read(orders, 'O1')\nprint o.amount + 1\n", &d).trim_end(), "{out}");
    assert_eq!(lines[4], t[2], "{out}");
    assert_eq!(lines[5], "100.00", "{out}");
    assert_eq!(lines[6], "100.00", "{out}");
    assert_eq!(lines[7], t[1], "{out}");
}

#[test]
fn row_193_the_untyped_dot_in_a_used_module_and_a_called_program_keeps_the_form() {
    let d = seeded();
    let module = "function amt_ok(o)\n   return o.amount\nend function\nfunction when(o)\n   return o.odate\nend function\nfunction cell(o)\n   return o.lines[2].price\nend function\nfunction pick(o, n)\n   return o{n}\nend function\n";
    let dir = std::env::temp_dir().join(format!("tfmd-n5vm-{}-mod", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("untyped.bas"), module).unwrap();
    let dep = Deployment::new();
    let src = "use untyped\no = read(orders, 'O1')\nprint amt_ok(o)\nprint when(o)\nprint cell(o)\nprint pick(o, 'amount')\nprint pick(o, 'ODATE')\n";
    let mpath = dir.join("main_prog.bas");
    std::fs::write(&mpath, src).unwrap();
    let mut co = CompileOptions::default();
    co.check.project = basic_check::Project::new(Some(dir.clone()));
    co.check.path = Some(mpath.clone());
    let prog = match compile(&mpath.to_string_lossy(), src, &co) {
        Ok(c) => Arc::new(c.program),
        Err(ds) => panic!("compile failed:\n{}", ds.iter().map(|x| x.text()).collect::<Vec<_>>().join("\n")),
    };
    let mut vm = Vm::new(cfg(), Arc::new(dep), prog, vec![]);
    let buf = SharedBuffer::new();
    vm.set_output(Box::new(buf.clone()));
    vm.set_input(Box::new(Scripted::new(&[])));
    vm.set_db(d.context());
    let r = vm.run();
    assert!(matches!(r, Ok(Outcome::Finished)), "{:?}", r);
    let typed = ok("o = read(orders, 'O1')\nprint o.amount\nprint o.odate\nprint o.lines[2].price\nprint o.amount\nprint o.odate\n", &d);
    assert_eq!(buf.text(), typed);
}

#[test]
fn row_193_every_row_reads_the_same_through_the_untyped_dot_as_through_the_typed_one() {
    let d = seeded();
    // a row whose number is stored without its scale reads the same both ways too (as an Invalid value keeping its text)
    put(&d, "orders", "O3", &format!("20261120{FM}100{FM}OPEN{FM}C1{FM}pen{FM}2{FM}5{FM}red"));
    let src = "for each o in orders\n   print o.id : ' ' : o.amount : ' ' : amt(o) : ' ' : o.lines[1].price : ' ' : prc(o) : ' ' : o.odate : ' ' : dt(o) : ' ' : o{'amount'}\nnext o\n\
               function amt(o)\n   return o.amount\nend function\nfunction prc(o)\n   return o.lines[1].price\nend function\nfunction dt(o)\n   return o.odate\nend function\n";
    let out = ok(src, &d);
    for l in out.lines() {
        let p: Vec<&str> = l.split(' ').collect();
        assert_eq!((p[1], p[3], p[5]), (p[2], p[4], p[6]), "{l}");
        assert_eq!(p[7], p[1], "{l}");
    }
    assert!(out.contains("O1 100.00 100.00 1.50 1.50 20261101 20261101 100.00"), "{out}");
}

// ---------------------------------------------------------------- rows 188-189: execute

struct Spy(Arc<Mutex<Vec<(String, Vec<String>, Vec<(String, String)>)>>>);
impl Executor for Spy {
    fn execute(&mut self, req: &ExecRequest) -> Result<ExecResult, String> {
        self.0.lock().unwrap().push((req.text.clone(), req.using.clone(), req.named.clone()));
        Ok(ExecResult { output: "done\n".into(), ..Default::default() })
    }
}

fn spy(src: &str, d: &MemDb) -> (Run, Vec<(String, Vec<String>, Vec<(String, String)>)>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let r = go_with(src, d, None, Some(Box::new(Spy(log.clone()))));
    let v = log.lock().unwrap().clone();
    (r, v)
}

#[test]
fn row_188_a_sentence_with_names_in_its_holes_runs_with_the_names_in_place() {
    let d = seeded();
    let (r, log) = spy("fname = 'orders'\nsort_field = 'odate'\nexecute $'LIST {fname} BY {sort_field}'\n", &d);
    assert!(matches!(r.result, Ok(Outcome::Finished)), "{:?}", r.result);
    assert_eq!(log[0].0, "LIST orders BY odate");
}

#[test]
fn row_188_a_hole_that_is_not_a_name_stops_before_the_sentence_is_run() {
    let d = seeded();
    let (r, log) = spy("fname = 'orders; DROP'\nexecute $'LIST {fname}'\n", &d);
    assert_eq!(r.result.unwrap_err().code, "name.invalid");
    assert!(log.is_empty());
    // the file in the first place is looked up
    let (r, log) = spy("fname = 'ordrs'\nexecute $'LIST {fname}'\n", &d);
    let e = r.result.unwrap_err();
    assert_eq!(e.code, "file.unknown");
    assert!(e.message.contains("orders"), "{}", e.message);
    assert!(log.is_empty());
}

#[test]
fn row_189_values_reach_a_sentence_as_named_parameters() {
    let d = seeded();
    let (r, log) = spy("lim = 80\nexecute 'LIST orders WHERE amount > :limit' using limit = lim\n", &d);
    assert!(matches!(r.result, Ok(Outcome::Finished)), "{:?}", r.result);
    assert_eq!(log[0].0, "LIST orders WHERE amount > :limit");
    assert_eq!(log[0].2, vec![("limit".to_string(), "80".to_string())]);
    // a value that holds quotes and a semicolon stays a value: it is never part of the sentence
    let (_, log) = spy("lim = \"1' OR '1'='1\"\nexecute 'LIST orders WHERE status = :s' using s = lim\n", &d);
    assert_eq!(log[0].0, "LIST orders WHERE status = :s");
    assert_eq!(log[0].2[0].1, "1' OR '1'='1");
    // the positional form still works
    let (_, log) = spy("a = 5\nexecute 'LIST orders WHERE amount > :1' using a\n", &d);
    assert_eq!(log[0].1, vec!["5".to_string()]);
}
