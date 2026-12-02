// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//! The defects the writer of chapter 7 found (`modules/basic-2b2/brief-ch7-defects.md`, names "Decided" 12-15), each on a REAL database
//! whose catalog is built twice - once with CAPITAL field names, as the book's shop has them, once in lower case - and a program that
//! always writes the names in lower case: group-row members matched ignoring case (read, assigned, refs followed), a row that never
//! takes a new key, a `where` that compares as the query does, `rec<3>` refused where the catalog is known, a rule violation that is
//! `record.invalid`.
mod common;
use basic_vm::harness::run_basic_cmd;
use basic_vm::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use text::json::{self, Json};

static N: AtomicU32 = AtomicU32::new(0);
const FM: &str = "\u{1d}";
const VM: &str = "\u{1e}";

struct Shop {
    dir: PathBuf,
    base: PathBuf,
    up: bool,
    db: Option<db::Database>,
}

impl Shop {
    fn new(up: bool) -> Shop {
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("tfmd-c7-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("shop");
        let key = db::master::generate(&db::master::next_to(&base)).unwrap();
        let d = db::Database::create(&base, &key).unwrap();
        let s = Shop { dir, base, up, db: Some(d) };
        let c = |t: &str| if up { t.to_uppercase() } else { t.to_lowercase() };
        s.op(&format!(r#"{{"op":"create_file","file":"{}"}}"#, c("customers")));
        s.op(&format!(r#"{{"op":"define_field","file":"customers","name":"{}","pos":1,"type":"text"}}"#, c("name")));
        s.op(&format!(r#"{{"op":"define_field","file":"customers","name":"{}","pos":2,"type":"text","ci":true}}"#, c("state")));
        s.op(&format!(r#"{{"op":"create_file","file":"{}"}}"#, c("products")));
        s.op(&format!(r#"{{"op":"define_field","file":"products","name":"{}","pos":1,"type":"text"}}"#, c("name")));
        s.op(&format!(r#"{{"op":"create_file","file":"{}"}}"#, c("orders")));
        s.op(&format!(r#"{{"op":"define_field","file":"orders","name":"{}","pos":1,"type":"text","allowed":["OPEN","PAID"]}}"#, c("status")));
        s.op(&format!(r#"{{"op":"define_field","file":"orders","name":"{}","pos":2,"type":"ref","ref":{{"file":"customers","reverse":"orders_placed"}}}}"#, c("customer")));
        s.op(&format!(r#"{{"op":"define_field","file":"orders","name":"{}","pos":3,"type":"ref","ref":{{"file":"products","reverse":"lines_of"}},"list":true,"group":"{}"}}"#, c("product"), c("lines")));
        s.op(&format!(r#"{{"op":"define_field","file":"orders","name":"{}","pos":4,"type":"integer","list":true,"group":"{}"}}"#, c("qty"), c("lines")));
        s.op(r#"{"op":"create_file","file":"scratch"}"#);
        s.put("customers", "C1", &["Ann", "CA"]);
        s.put("customers", "C2", &["Bob", "NY"]);
        s.put("customers", "C3", &["Cy", "Ca"]);
        s.put("products", "P1", &["pen"]);
        s.put("products", "P2", &["ink"]);
        s.put("orders", "O1", &["OPEN", "C1", &format!("P1{VM}P2"), &format!("2{VM}5")]);
        s.op(&format!(r#"{{"op":"set_checked","file":"orders","field":"{}"}}"#, c("status")));
        s.op(&format!(r#"{{"op":"set_checked","file":"orders","field":"{}"}}"#, c("customer")));
        s
    }

    fn d(&self) -> &db::Database {
        self.db.as_ref().unwrap()
    }

    fn op(&self, j: &str) {
        self.d().catalog().apply("t", "t", &json::parse(j).unwrap()).unwrap_or_else(|e| panic!("{} failed: {}", j, e));
    }

    fn ks(&self, file: &str) -> u32 {
        self.d().catalog().state().file(file).unwrap().unwrap().row.ks
    }

    fn put(&self, file: &str, id: &str, fields: &[&str]) {
        self.d().session().write(self.ks(file), id.as_bytes(), fields.join(FM).as_bytes()).unwrap();
    }

    fn stored(&self, file: &str, id: &str) -> Option<String> {
        self.d().session().read(self.ks(file), id.as_bytes()).unwrap().map(|b| String::from_utf8(b).unwrap())
    }

    /// Run `src` (compiled as written, no catalog) against the database: the output and the run's result.
    fn go(&self, src: &str) -> (String, Result<Outcome, RunError>) {
        let prog = match basic_compile::compile("t.bas", src, &basic_compile::CompileOptions::default()) {
            Ok(c) => std::sync::Arc::new(c.program),
            Err(ds) => panic!("compile failed:\n{}", ds.iter().map(|x| x.text()).collect::<Vec<_>>().join("\n")),
        };
        let mut vm = Vm::new(common::cfg(), std::sync::Arc::new(basic_compile::Deployment::new()), prog, vec![]);
        let buf = SharedBuffer::new();
        vm.set_output(Box::new(buf.clone()));
        let d = self.d();
        vm.set_db(DbContext { db: d.txn().clone(), session: d.session(), catalog: d.catalog().clone() });
        let r = vm.run();
        (buf.text(), r)
    }

    fn ok(&self, src: &str) -> String {
        let (out, r) = self.go(src);
        match r {
            Ok(Outcome::Finished) => out,
            other => panic!("{:?} (output {:?}) for\n{}", other, out, src),
        }
    }

    fn code(&self, src: &str) -> String {
        let (out, r) = self.go(src);
        match r {
            Err(e) => e.code.to_string(),
            other => panic!("expected an error, got {:?} (output {:?}) for\n{}", other, out, src),
        }
    }
}

impl Drop for Shop {
    fn drop(&mut self) {
        self.db = None;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn both(f: impl Fn(&Shop)) {
    for up in [true, false] {
        f(&Shop::new(up));
    }
}

#[test]
fn item_1_row_members_are_matched_ignoring_case() {
    both(|s| {
        let out = s.ok("order = read(orders, 'O1')\nline = order.lines[1]\nprint line.qty\nprint order.lines[2].qty\nprint sum(l.qty for l in order.lines)\nprint any(l.qty > 4 for l in order.lines)\nprint count(l in order.lines where l.qty > 2)\nfor each l in order.lines\n   print l.qty\nnext l\nprint order.lines.qty..count\n");
        assert_eq!(out, "2\n5\n7\n1\n1\n2\n5\n2\n", "capitals: {}", s.up);
    });
}

#[test]
fn item_2_a_row_assignment_assigns_and_a_missing_member_is_an_error() {
    both(|s| {
        s.ok("order = read(orders, 'O1')\norder.lines[2].qty = 4\nprint order.lines[2].qty\nwrite order\n");
        assert_eq!(s.stored("orders", "O1").unwrap(), format!("OPEN{FM}C1{FM}P1{VM}P2{FM}2{VM}4"), "capitals: {}", s.up);
        // a member the group does not have: an error naming it, never a no-op and never a new key
        assert_eq!(s.code("order = read(orders, 'O1')\norder.lines[2].qtx = 4\n"), "collection.no_element");
        assert_eq!(s.stored("orders", "O1").unwrap(), format!("OPEN{FM}C1{FM}P1{VM}P2{FM}2{VM}4"));
    });
}

#[test]
fn item_2_and_decision_14_a_copied_row_is_still_a_row_of_its_group() {
    both(|s| {
        assert_eq!(s.code("order = read(orders, 'O1')\nrow = order.lines[2]\nrow.qtx = 9\n"), "collection.no_element");
        assert_eq!(s.code("order = read(orders, 'O1')\nrow = order.lines[2]\nprint row.qtx\n"), "collection.no_element");
        // the group's own members, in any case, assign the copy and add no key
        let out = s.ok("order = read(orders, 'O1')\nrow = order.lines[2]\nrow.qty = 9\nprint row.qty\nprint row..count\nprint order.lines[2].qty\n");
        assert_eq!(out, "9\n2\n5\n", "capitals: {}", s.up);
        // a collection literal still takes new keys
        assert_eq!(s.ok("c = { a: 1 }\nc.b = 2\nprint c..count\nprint c.b\n"), "2\n2\n");
    });
}

#[test]
fn item_3_a_where_compares_as_the_query_does() {
    both(|s| {
        let out = s.ok("for each c in customers where c.state = 'ca'\n   print c.name\nnext c\nprint count(c in customers where c.state = 'CA')\nprint count(c in customers where c.name = 'ann')\nprint count(c in customers where c.name = 'Ann')\nprint count(c in customers where c.state <> 'ca')\nprint count(o in orders where o.customer.state = 'ca')\nprint count(c in customers where c.state > 'ca')\n");
        assert_eq!(out, "Ann\nCy\n2\n0\n1\n1\n1\n1\n", "capitals: {}", s.up);
        // outside a where a case-blind field is still plain text
        assert_eq!(s.ok("c = read(customers, 'C1')\nprint c.state = 'ca'\nprint c.state = 'CA'\n"), "0\n1\n");
    });
}

#[test]
fn item_4_a_ref_member_of_a_row_is_followed() {
    both(|s| {
        let out = s.ok("order = read(orders, 'O1')\nline = order.lines[1]\nprint line.product.name\nprint order.lines[2].product.name\nfor each l in order.lines\n   print l.product.name\nnext l\nprint count(l in order.lines where l.product.name = 'ink')\nprint line.product\n");
        assert_eq!(out, "pen\nink\npen\nink\n1\nP1\n", "capitals: {}", s.up);
    });
}

#[test]
fn item_5_positional_reading_of_a_described_file_is_refused_where_the_catalog_is_known() {
    // the check with the database's catalog
    let mut s = Shop::new(true);
    let doc = catalog::schema::describe(&s.d().catalog().state(), &|_| true).to_text();
    let mut co = basic_compile::CompileOptions::default();
    co.check.catalog = Some(basic_check::Catalog::from_text(&doc, "t").unwrap());
    let err = basic_compile::compile("t.bas", "order = read(orders, 'O1')\nprint order<2>\n", &co).err().expect("a compile error");
    let text = err.iter().map(|d| format!("{}: {}", d.code, d.message)).collect::<Vec<_>>().join("\n");
    assert!(text.contains("B0222") && text.contains("order.CUSTOMER"), "{}", text);
    // `tfmd basic run --db` refuses it the same way; by name and on a file with no field names it runs
    let (dir, base) = (s.dir.clone(), s.base.clone());
    s.db = None;
    let prog = |name: &str, src: &str| {
        let p = dir.join(name);
        std::fs::write(&p, src).unwrap();
        vec![b"run".to_vec(), p.to_string_lossy().as_bytes().to_vec(), b"--db".to_vec(), base.to_string_lossy().as_bytes().to_vec()]
    };
    assert_eq!(run_basic_cmd(&prog("pos.bas", "order = read(orders, 'O1')\nprint order<1>\n")), 1, "order<1> on a described file");
    assert_eq!(run_basic_cmd(&prog("name.bas", "order = read(orders, 'O1')\nprint order.status\n")), 0, "order.status");
    assert_eq!(run_basic_cmd(&prog("scratch.bas", "r = read_or_new(scratch, 'S1')\nprint r<1>\n")), 0, "a file with no field names stays positional");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn decision_13_a_checked_fields_rule_violation_is_record_invalid() {
    both(|s| {
        let c = |t: &str| if s.up { t.to_uppercase() } else { t.to_lowercase() };
        let out = s.ok("order = read(orders, 'O1')\norder.status = 'LOST'\ntry\n   write order\ncatch as err\n   print err.code\n   print err.field\n   print err.message\nend try\n");
        let mut l = out.lines();
        assert_eq!(l.next(), Some("record.invalid"), "{}", out);
        assert_eq!(l.next(), Some(c("status").as_str()), "{}", out);
        assert!(l.next().unwrap().contains("not one of OPEN, PAID"), "{}", out);
        // a bare catch takes it (it is the program's data, not something it caused)
        assert_eq!(s.ok("order = read(orders, 'O1')\norder.status = 'LOST'\ntry\n   write order\ncatch\n   print 'bare'\nend try\n"), "bare\n");
        // a reference to a record that is not there
        let out = s.ok("order = read(orders, 'O1')\norder.customer = 'C9'\ntry\n   write order\ncatch as err\n   print err.code\n   print err.field\nend try\n");
        assert_eq!(out, format!("record.invalid\n{}\n", c("customer")));
        // the record is unchanged
        assert_eq!(s.stored("orders", "O1").unwrap(), format!("OPEN{FM}C1{FM}P1{VM}P2{FM}2{VM}5"));
        // a delete that others point at is an action refused, not a value that does not fit
        assert_eq!(s.code("delete customers, 'C1'\n"), "sys.trigger.refused");
    });
}

#[test]
fn the_catalog_json_is_what_the_checker_reads() {
    let s = Shop::new(true);
    let doc = catalog::schema::describe(&s.d().catalog().state(), &|_| true).to_text();
    let cat = basic_check::Catalog::from_text(&doc, "t").unwrap();
    assert!(cat.files.contains_key("orders") && cat.detail["orders"].groups.contains_key("lines"), "{:?}", cat.files.keys().collect::<Vec<_>>());
    let _: Json = json::parse(&doc).unwrap();
}
