// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The browser-BASIC trial's native side (2 Dec 2026): the SAME program that runs in the page is checked against the browser
//! subset and run against a scripted form, with no browser (the agent-friendly path).  A sketch, not a product.

use basic_vm::browserhost::{run_event, Change};

const QTY_CHANGED: &str = "program qty_changed
   q = form_get('qty')
   price = form_get('price')
   call form_set('total', q * price)
   if q > 10 then
      call form_set('note', 'bulk order')
      call form_show('note', true)
      call form_message('Large quantity: the server will confirm the price')
      call form_server('check_stock', q)
   else
      call form_show('note', false)
   end if
   call form_focus('qty')
end
";

fn form(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

#[test]
fn a_browser_event_runs_against_a_scripted_form() {
    let vals = form(&[("qty", "12"), ("price", "3.50"), ("total", ""), ("note", "")]);
    let r = run_event(QTY_CHANGED, &vals, 1_800_000_000).expect("compiles as a browser program");
    assert!(r.error.is_none(), "{:?}", r.error.map(|e| e.message));
    assert_eq!(
        r.changes,
        vec![
            Change::Set { name: "total".into(), value: "42".into() },
            Change::Set { name: "note".into(), value: "bulk order".into() },
            Change::Show { name: "note".into(), flag: true },
            Change::Message("Large quantity: the server will confirm the price".into()),
            Change::Server { event: "check_stock".into(), args: vec!["12".into()] },
            Change::Focus("qty".into()),
        ]
    );
    assert_eq!(r.values.iter().find(|(n, _)| n == "total").map(|(_, v)| v.as_str()), Some("42"));
    // the small quantity takes the other branch
    let vals = form(&[("qty", "2"), ("price", "3.50"), ("total", ""), ("note", "")]);
    let r = run_event(QTY_CHANGED, &vals, 1_800_000_000).unwrap();
    assert_eq!(r.changes.len(), 3, "{:?}", r.changes);
    assert!(r.to_json().starts_with("{\"changes\":[{\"do\":\"set\""), "{}", r.to_json());
}

#[test]
fn the_browser_checker_refuses_what_a_page_does_not_have() {
    let refused = [
        ("delete orders, 'A1'", "B0280"),
        ("write 'x' to orders, 'A1'", "B0280"),
        ("x = read(orders, 'A1')", "B0280"),
        ("for each o in orders\n      print o\n   next o", "B0280"),
        ("transaction\n      print 1\n   end transaction", "B0280"),
        ("execute 'LIST orders'", "B0280"),
        ("sleep 1", "B0280"),
        ("call ship_order('A1')", "B0281"),
        ("call form_get('a')", "B0281"),
        ("call form_set('a')", "B0281"),
    ];
    for (body, code) in refused {
        let src = format!("program t\n   {}\nend\n", body);
        match run_event(&src, &[], 0) {
            Ok(_) => panic!("{:?} should be refused", body),
            Err(ds) => assert!(ds.iter().any(|d| d.code == code), "{:?}: {:?}", body, ds.iter().map(|d| (d.code, d.line, d.message.clone())).collect::<Vec<_>>()),
        }
    }
}

#[test]
fn a_page_event_never_hangs_and_an_unknown_control_is_an_error() {
    let r = run_event("program t\n   loop\n      x = 1\n   repeat\nend\n", &[], 0);
    let e = r.expect("compiles").error.expect("stopped by the step budget");
    assert_eq!(e.code, "sys.limit.steps", "{}", e.message);
    let r = run_event("program t\n   x = form_get('nope')\n   print x\nend\n", &form(&[("a", "1")]), 0).unwrap();
    assert!(r.error.is_some_and(|e| e.message.contains("nope")));
}
