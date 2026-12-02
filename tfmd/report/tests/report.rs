// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The report writer, stage 1, against a real database: an invoice-like report (orders with their lines as
//! nested detail, a break per customer with subtotals, a grand total, a running total), parameters, a saved
//! query as the data, the generated default report, masking, and the three renderers.  Every expected value
//! below was worked out by hand from the five orders of `Env::shop`.

mod common;

use common::*;
use report::doc::Content;
use report::textout::{self, TextOpts};
use report::{csv, html};

const TREE: &str = r#"{"verb":"list","file":"ORDERS","columns":[{"expr":{"path":["CUSTOMER","NAME"]},"as":"CUSTOMER"},{"expr":{"path":["ORDER_DATE"]},"as":"DATE"},{"expr":{"path":["STATUS"]}},{"expr":{"path":["AMOUNT"]}},{"expr":{"path":["LINES","ITEM"]},"as":"ITEM"},{"expr":{"path":["LINES","QTY"]},"as":"QTY"},{"expr":{"path":["LINES","PRICE"]},"as":"PRICE"}],"where":{"test":{"quant":"any","expr":{"path":["AMOUNT"]},"op":">=","value":{"param":"min"}}},"sort":[{"expr":{"path":["ORDER_DATE"]},"desc":false,"explode":false}]}"#;

fn invoice() -> String {
    format!(
        r##"{{"webmv":1,"title":"Orders by customer","data":{{"tree":{}}},
"params":[{{"name":"min","type":"number","default":0,"label":"Smallest order"}}],
"computed":[{{"name":"LINE_TOTAL","expr":"QTY * PRICE","decimals":2}}],
"report_header":[{{"text":"Orders of at least {{:min}}","bold":true}}],
"page_header":[{{"text":"{{title}}","width":70}},{{"page":true,"align":"right","width":30}}],
"breaks":[{{"field":"CUSTOMER","header":[{{"text":"Customer: {{CUSTOMER}}","bold":true}}],
  "footer":[{{"text":"Subtotal {{CUSTOMER}}","width":60}},{{"aggregate":{{"fn":"sum","field":"AMOUNT"}},"decimals":2,"thousands":true,"width":40}}]}}],
"detail":[{{"field":"ID","width":15}},{{"field":"DATE","width":25}},{{"field":"STATUS","width":20}},{{"field":"AMOUNT","width":20}},{{"aggregate":{{"fn":"running","field":"AMOUNT"}},"label":"Running","width":20}}],
"nested":[{{"group":"LINES","detail":[{{"field":"ITEM"}},{{"field":"QTY"}},{{"field":"PRICE"}},{{"field":"LINE_TOTAL"}}],
  "footer":[{{"text":"Lines"}},{{"aggregate":{{"fn":"sum","field":"LINE_TOTAL"}}}}]}}],
"report_footer":[{{"text":"Grand total"}},{{"aggregate":{{"fn":"sum","field":"AMOUNT"}},"decimals":2,"thousands":true}},{{"aggregate":{{"fn":"count"}}}},
  {{"text":"Mean {{mean(AMOUNT)|decimals=2}} min {{min(AMOUNT)}} max {{max(AMOUNT)}}","row":2}}]}}"##,
        TREE
    )
}

#[test]
fn an_invoice_like_report_has_bands_breaks_nested_lines_and_totals() {
    let e = Env::shop();
    let doc = e.run(&invoice(), None, &[]).unwrap();
    let want = [
        "report-header | Orders of at least 0",
        "group-header | Customer: Acme Tools",
        "detail | o1 | 2026-04-01 | OPEN | 100.00 | 100.00",
        "nested-detail | Widget | 2 | 25.00 | 50.00",
        "nested-detail | Gadget | 1 | 50.00 | 50.00",
        "nested-footer | Lines | 100.00",
        "detail | o2 | 2026-04-09 | PAID | 250.50 | 350.50",
        "nested-detail | Bolt | 10 | 1.50 | 15.00",
        "nested-detail | Panel | 3 | 78.50 | 235.50",
        "nested-footer | Lines | 250.50",
        "detail | o5 | 2026-05-02 | OPEN | 10.00 | 360.50",
        "nested-detail | Glue | 4 | 2.50 | 10.00",
        "nested-footer | Lines | 10.00",
        "group-footer | Subtotal Acme Tools | 360.50",
        "group-header | Customer: Blue Fox",
        "detail | o3 | 2026-04-10 | OPEN | 75.25 | 435.75",
        "nested-detail | Hinge | 1 | 75.25 | 75.25",
        "nested-footer | Lines | 75.25",
        "detail | o4 | 2026-04-12 | PAID | 20.00 | 455.75",
        "nested-footer | Lines | 0.00",
        "group-footer | Subtotal Blue Fox | 95.25",
        "report-footer | Grand total | 455.75 | 5",
        "report-footer | Mean 91.15 min 10.00 max 250.50",
    ];
    assert_eq!(dump(&doc), want);
    assert_eq!(doc.records, 5);
    // numbers are right aligned, text left, and the page header carries a page number to fill in
    let detail = doc.body.iter().find(|b| b.kind.class() == "detail").unwrap();
    assert_eq!(detail.rows[0][3].align.name(), "right");
    assert_eq!(detail.rows[0][1].align.name(), "left");
    assert_eq!(doc.page_header[0][1].text(2, 7), "Page 2 of 7");
    assert_eq!(doc.page_header[0][0].text(1, 1), "Orders by customer");
    assert_eq!((doc.page_header[0][0].width, doc.page_header[0][1].width), (70, 30));
    // the elements without a width share what is left: Lines (nested footer) is half of the line
    let nf = doc.body.iter().find(|b| b.kind.class() == "nested-footer").unwrap();
    assert_eq!((nf.rows[0][0].width, nf.rows[0][1].width), (50, 50));
}

#[test]
fn a_parameter_narrows_the_data_and_every_total_follows() {
    let e = Env::shop();
    // :min = 20 leaves o1 100.00, o2 250.50, o3 75.25 and o4 20.00 (>= is inclusive): 445.75 over 4 orders
    let d = dump(&e.run(&invoice(), None, &[("min", "20")]).unwrap());
    assert!(d.contains(&"report-header | Orders of at least 20".to_string()), "{:?}", d);
    assert!(d.contains(&"group-footer | Subtotal Acme Tools | 350.50".to_string()));
    assert!(d.contains(&"group-footer | Subtotal Blue Fox | 95.25".to_string()));
    assert!(d.contains(&"detail | o4 | 2026-04-12 | PAID | 20.00 | 445.75".to_string()));
    assert!(d.contains(&"report-footer | Grand total | 445.75 | 4".to_string()));
    // 445.75 / 4 = 111.4375, shown with two decimals
    assert!(d.contains(&"report-footer | Mean 111.44 min 20.00 max 250.50".to_string()), "{:?}", d);
    assert!(!d.iter().any(|l| l.contains("o5")));
    // a value that does not fit its type is refused before the query runs
    let err = e.run(&invoice(), None, &[("min", "lots")]).unwrap_err();
    assert!(err.message.contains("parameter min") && err.message.contains("not a number"), "{}", err);
    let err = e.run(&invoice(), None, &[("nope", "1")]).unwrap_err();
    assert!(err.message.contains("no parameter nope") && err.message.contains("min"), "{}", err);
}

#[test]
fn a_required_parameter_is_asked_for() {
    let e = Env::shop();
    let r = r#"{"webmv":1,"title":"t","data":{"tree":{"verb":"list","file":"ORDERS","where":{"test":{"quant":"any","expr":{"path":["STATUS"]},"op":"=","value":{"param":"s"}}}}},
      "params":[{"name":"s","type":"text","required":true,"label":"Status"}],"detail":[{"field":"ID"}]}"#;
    let err = e.run(r, None, &[]).unwrap_err();
    assert!(err.message.contains("parameter s is required") && err.message.contains("Status"), "{}", err);
    let d = dump(&e.run(r, None, &[("s", "PAID")]).unwrap());
    assert_eq!(d, ["detail | o2", "detail | o4"]);
}

#[test]
fn the_data_may_be_a_saved_query_with_its_fixed_condition_and_its_parameters() {
    let e = Env::shop();
    let saved = r#"{"webmv":1,"title":"Orders","sentence":"LIST ORDERS STATUS AMOUNT WHERE AMOUNT >= :min","where_fixed":"STATUS = \"PAID\"","params":[{"name":"min","type":"number"}]}"#;
    let r = r#"{"webmv":1,"title":"Paid","data":{"query":"orders"},"detail":[{"field":"ID"},{"field":"AMOUNT"}],
      "report_footer":[{"text":"{count} paid, {sum(AMOUNT)}"}]}"#;
    let d = dump(&e.run(r, Some(saved), &[("min", "0")]).unwrap());
    assert_eq!(d, ["detail | o2 | 250.50", "detail | o4 | 20.00", "report-footer | 2 paid, 270.50"]);
    let d = dump(&e.run(r, Some(saved), &[("min", "100")]).unwrap());
    assert_eq!(d, ["detail | o2 | 250.50", "report-footer | 1 paid, 250.50"]);
    // the saved query's own parameter is asked for; without it the query says so
    let err = e.run(r, Some(saved), &[]).unwrap_err();
    assert!(err.code == "report.query" && err.message.contains("min"), "{}", err);
}

#[test]
fn rows_are_put_in_break_order_and_a_summary_report_has_no_detail() {
    let e = Env::shop();
    // two levels: status, then customer; no detail band, only footers
    let r = format!(
        r#"{{"webmv":1,"title":"Summary","data":{{"tree":{}}},"params":[{{"name":"min","type":"number","default":0}}],
        "breaks":[{{"field":"STATUS","footer":[{{"text":"{{STATUS}}"}},{{"aggregate":{{"fn":"count"}}}},{{"aggregate":{{"fn":"sum","field":"AMOUNT"}}}}]}},
                  {{"field":"CUSTOMER","footer":[{{"text":"  {{CUSTOMER}}"}},{{"aggregate":{{"fn":"count"}}}},{{"aggregate":{{"fn":"max","field":"AMOUNT"}}}}]}}]}}"#,
        TREE
    );
    let d = dump(&e.run(&r, None, &[]).unwrap());
    assert_eq!(
        d,
        [
            // OPEN: o1 100.00 (Acme), o5 10.00 (Acme), o3 75.25 (Blue Fox)
            "group-footer |   Acme Tools | 2 | 100.00",
            "group-footer |   Blue Fox | 1 | 75.25",
            "group-footer | OPEN | 3 | 185.25",
            // PAID: o2 250.50 (Acme), o4 20.00 (Blue Fox)
            "group-footer |   Acme Tools | 1 | 250.50",
            "group-footer |   Blue Fox | 1 | 20.00",
            "group-footer | PAID | 2 | 270.50",
        ]
    );
}

#[test]
fn the_default_report_lists_every_field_with_the_id_first_and_renders_as_text() {
    let e = Env::shop();
    let doc = e.default_doc("CUSTOMERS", &query::OpenHost);
    assert_eq!(dump(&doc), ["detail | c1 | Acme Tools | West", "detail | c2 | Blue Fox | East", "detail | c3 | Cyan Co | West", "report-footer | 3 record(s)"]);
    assert_eq!(doc.page_header.len(), 2, "the headings and a rule");
    let heads: Vec<String> = doc.page_header[0].iter().map(|c| c.text(1, 1)).collect();
    assert_eq!(heads, ["ID", "NAME", "REGION"]);
    // 40 columns: three cells of 33, 33 and 34 percent share 38 columns after the two gaps -> 12, 12, 14
    let t = textout::render(&doc, &TextOpts { width: 40, lines_per_page: None });
    let want = format!(
        "{:<12} {:<12} {}\n{}\n{:<12} {:<12} {}\n{:<12} {:<12} {}\n{:<12} {:<12} {}\n3 record(s)\n{:>40}\n",
        "ID",
        "NAME",
        "REGION",
        "-".repeat(40),
        "c1",
        "Acme Tools",
        "West",
        "c2",
        "Blue Fox",
        "East",
        "c3",
        "Cyan Co",
        "West",
        "Page 1 of 1"
    );
    assert_eq!(t, want);
    // pages of five lines: a two-line page header, a one-line footer, two body lines each
    let t = textout::render(&doc, &TextOpts { width: 40, lines_per_page: Some(5) });
    assert!(t.contains("Page 1 of 2") && t.contains("Page 2 of 2") && !t.contains("Page 3"), "{}", t);
    let pages: Vec<&str> = t.split("\n\n").collect();
    assert_eq!(pages.len(), 2, "{:?}", t);
    assert!(pages[0].contains("c2") && !pages[0].contains("c3"), "{}", pages[0]);
    assert!(pages[1].contains("c3") && pages[1].contains("3 record(s)"), "{}", pages[1]);
    // every page starts with the headings
    assert!(pages[1].starts_with("ID "), "{}", pages[1]);
}

#[test]
fn a_long_value_wraps_inside_its_cell_and_a_wide_character_counts_two_columns() {
    let e = Env::shop();
    e.put("CUSTOMERS", &[("c4", rec(&["Averyveryverylongcustomername", "West"])), ("c5", rec(&["\u{4e2d}\u{6587}\u{540d}", "East"]))]);
    let doc = e.default_doc("CUSTOMERS", &query::OpenHost);
    let t = textout::render(&doc, &TextOpts { width: 40, lines_per_page: None });
    let lines: Vec<&str> = t.lines().collect();
    let i = lines.iter().position(|l| l.starts_with("c4")).unwrap();
    assert!(lines[i].contains("Averyveryver") && lines[i + 1].trim_start().starts_with("ylongcustom"), "{:?}", &lines[i..i + 3]);
    // a CJK name of three characters is six columns: REGION starts in the same column as in the other rows
    let c5 = lines.iter().find(|l| l.starts_with("c5")).unwrap();
    let c1 = lines.iter().find(|l| l.starts_with("c1")).unwrap();
    assert_eq!(text::width::display_width(&c5[..c5.find("East").unwrap()]), text::width::display_width(&c1[..c1.find("West").unwrap()]));
}

#[test]
fn text_output_never_carries_a_control_character_of_the_data() {
    let e = Env::shop();
    e.put("CUSTOMERS", &[("c9", rec(&["Evil\u{1b}[31m red", "West"]))]);
    let doc = e.default_doc("CUSTOMERS", &query::OpenHost);
    let t = textout::render(&doc, &TextOpts::default());
    assert!(!t.contains('\u{1b}'), "{:?}", t);
    assert!(t.contains("Evil [31m red"));
}

#[test]
fn html_is_one_self_contained_page_with_every_text_escaped_and_no_script() {
    let e = Env::shop();
    e.put("CUSTOMERS", &[("c8", rec(&["<script>alert(1)</script> \"q\" & 'x'", "<img src=x onerror=alert(1)>"]))]);
    let doc = e.default_doc("CUSTOMERS", &query::OpenHost);
    let h = html::render(&doc);
    let low = h.to_ascii_lowercase();
    assert!(!low.contains("<script") && !low.contains("<img"), "{}", h);
    assert!(h.contains("&lt;script&gt;alert(1)&lt;/script&gt; &quot;q&quot; &amp; &#39;x&#39;"), "{}", h);
    assert!(h.contains("&lt;img src=x onerror=alert(1)&gt;"));
    // no element is made of data: every tag is one this renderer writes, and none has an attribute but class, lang, charset, name or content
    let allowed = ["!DOCTYPE", "html", "/html", "head", "/head", "meta", "title", "/title", "style", "/style", "body", "/body", "table", "/table", "thead", "/thead", "tfoot", "/tfoot", "tbody", "/tbody", "tr", "/tr", "td", "/td", "section", "/section", "div", "/div", "hr", "p", "/p"];
    let mut tags = 0;
    for (i, _) in h.match_indices('<') {
        let end = h[i..].find('>').expect("a tag is closed") + i;
        let tag = &h[i + 1..end];
        let name = tag.split([' ', '>']).next().unwrap();
        assert!(allowed.contains(&name), "a tag of the renderer: <{}>", tag);
        if name.starts_with('!') {
            tags += 1;
            continue;
        }
        let mut bare = String::new();
        let mut quoted = false;
        for ch in tag.chars() {
            if ch == '"' {
                quoted = !quoted;
            } else if !quoted {
                bare.push(ch);
            }
        }
        for attr in bare.split_whitespace().skip(1) {
            let key = attr.split('=').next().unwrap();
            assert!(["class", "lang", "charset", "name", "content"].contains(&key), "attribute {} in <{}>", key, tag);
        }
        tags += 1;
    }
    assert!(tags > 20);
    assert!(!h.contains("<link") && !h.contains("href=") && !h.contains("javascript:"), "nothing external");
    // the page: A4 portrait, the header and footer repeated by the table, the page number in a margin box
    assert!(h.contains("@page { size: A4 portrait; margin: 15mm;"), "{}", h);
    assert!(h.contains("@bottom-right { content: \"Page \" counter(page) \" of \" counter(pages);"), "{}", h);
    // the default footer holds only the page number, which goes to the margin box: no footer rows to repeat
    assert!(h.contains("<thead>") && !h.contains("<tfoot>"));
    assert!(h.contains("<title>CUSTOMERS</title>"));
}

#[test]
fn a_title_that_looks_like_markup_cannot_leave_the_title_element_or_the_stylesheet() {
    let e = Env::shop();
    let r = r#"{"webmv":1,"title":"</title><script>x</script>","data":{"tree":{"verb":"list","file":"CUSTOMERS"}},
      "page_footer":[{"page":"</style><script>y</script> {page}","align":"left"}],"detail":[{"field":"NAME"}]}"#;
    let doc = e.run(r, None, &[]).unwrap();
    let h = html::render(&doc);
    assert!(!h.to_ascii_lowercase().contains("<script"), "{}", h);
    assert!(h.contains("<title>&lt;/title&gt;&lt;script&gt;x&lt;/script&gt;</title>"));
    assert!(h.contains("\\3c /style\\3e \\3c script\\3e y\\3c /script\\3e  \" counter(page)"), "{}", h);
    assert_eq!(h.matches("</style>").count(), 1);
}

#[test]
fn page_size_and_orientation_are_in_the_print_css() {
    let e = Env::shop();
    let r = r#"{"webmv":1,"title":"t","data":{"tree":{"verb":"list","file":"CUSTOMERS"}},"page":{"size":"Letter","orientation":"landscape","margin":8},"detail":[{"field":"NAME"}]}"#;
    let h = html::render(&e.run(r, None, &[]).unwrap());
    assert!(h.contains("@page { size: letter landscape; margin: 8mm;"), "{}", h);
}

#[test]
fn csv_is_the_data_one_row_per_record_or_per_line_without_the_layout() {
    let e = Env::shop();
    let doc = e.run(&invoice(), None, &[]).unwrap();
    let want = "ID,DATE,STATUS,AMOUNT,Running,ITEM,QTY,PRICE,LINE_TOTAL\r\n\
o1,2026-04-01,OPEN,100.00,100.00,Widget,2,25.00,50.00\r\n\
o1,2026-04-01,OPEN,100.00,100.00,Gadget,1,50.00,50.00\r\n\
o2,2026-04-09,PAID,250.50,350.50,Bolt,10,1.50,15.00\r\n\
o2,2026-04-09,PAID,250.50,350.50,Panel,3,78.50,235.50\r\n\
o5,2026-05-02,OPEN,10.00,360.50,Glue,4,2.50,10.00\r\n\
o3,2026-04-10,OPEN,75.25,435.75,Hinge,1,75.25,75.25\r\n\
o4,2026-04-12,PAID,20.00,455.75,,,,\r\n";
    assert_eq!(csv::render(&doc), want);
    // display formats are for pages: the file has the values as stored
    let f = r##"{"webmv":1,"title":"t","data":{"tree":{"verb":"list","file":"ORDERS","ids":["o2"],"columns":[{"expr":{"path":["ORDER_DATE"]}},{"expr":{"path":["AMOUNT"]}}]}},
      "detail":[{"field":"ID"},{"field":"ORDER_DATE","format":"dd mmm yyyy"},{"field":"AMOUNT","decimals":1,"currency":true,"thousands":true}]}"##;
    let doc = e.run(f, None, &[]).unwrap();
    assert_eq!(dump(&doc), ["detail | o2 | 09 Apr 2026 | $250.5"]);
    assert_eq!(csv::render(&doc), "ID,ORDER_DATE,AMOUNT\r\no2,2026-04-09,250.50\r\n");
    // a plain list report: a value with a comma or a quote is quoted, several values are joined with ;
    let r = r#"{"webmv":1,"title":"t","data":{"tree":{"verb":"list","file":"ORDERS","columns":[{"expr":{"path":["LINES","ITEM"]},"as":"ITEM"}],"ids":["o1","o3"]}},"detail":[{"field":"ID","label":"Order"},{"field":"ITEM"}]}"#;
    assert_eq!(csv::render(&e.run(r, None, &[]).unwrap()), "Order,ITEM\r\no1,Widget; Gadget\r\no3,Hinge\r\n");
    e.put("CUSTOMERS", &[("c7", rec(&["Smith, \"Bob\"", "West"]))]);
    assert!(csv::render(&e.default_doc("CUSTOMERS", &query::OpenHost)).contains("c7,\"Smith, \"\"Bob\"\"\",West\r\n"));
}

#[test]
fn a_masked_field_stays_masked_in_values_formulas_aggregates_and_every_output() {
    let e = Env::shop().with_people();
    let r = r#"{"webmv":1,"title":"People","data":{"tree":{"verb":"list","file":"PEOPLE"}},
      "computed":[{"name":"PAY2","expr":"SALARY * 2","decimals":2}],
      "detail":[{"field":"NAME"},{"field":"SSN"},{"field":"SALARY"},{"field":"PAY2"},{"formula":"SALARY + 1"},{"field":"AGE"}],
      "report_footer":[{"aggregate":{"fn":"sum","field":"SALARY"}},{"aggregate":{"fn":"sum","field":"AGE"}},{"aggregate":{"fn":"count","field":"SSN"}}]}"#;
    let masked = Guarded { can_decrypt: false };
    let doc = e.run_with(r, None, &[], &masked).unwrap();
    assert_eq!(dump(&doc), ["detail | Ann | *** | *** | *** | *** | 40", "detail | Bob | *** | *** | *** | *** | 30", "report-footer | *** | 70 | 2"]);
    assert!(doc.notes.iter().any(|n| n.contains("masked") && n.contains("SSN") && n.contains("SALARY")), "{:?}", doc.notes);
    for out in [html::render(&doc), csv::render(&doc), textout::render(&doc, &TextOpts::default())] {
        assert!(!out.contains("111-22-3333") && !out.contains("1000.00") && !out.contains("2500.50"), "{}", out);
        assert!(out.contains("***"));
    }
    // the same report for someone who may read them
    let open = Guarded { can_decrypt: true };
    let d = dump(&e.run_with(r, None, &[], &open).unwrap());
    assert_eq!(d, ["detail | Ann | 111-22-3333 | 1000.00 | 2000.00 | 1001 | 40", "detail | Bob | 444-55-6666 | 2500.50 | 5001.00 | 2501.5 | 30", "report-footer | 3500.50 | 70 | 2"]);
    // a break on a masked field is the query layer's refusal, not a report with the secret in its order
    let b = r#"{"webmv":1,"title":"t","data":{"tree":{"verb":"list","file":"PEOPLE"}},"breaks":[{"field":"SSN"}],"detail":[{"field":"NAME"}]}"#;
    let d = e.run_with(b, None, &[], &masked).unwrap();
    assert_eq!(dump(&d), ["detail | Ann", "detail | Bob"]);
}

#[test]
fn a_file_the_caller_may_not_read_is_refused_by_name() {
    struct NoOrders;
    impl query::Host for NoOrders {
        fn may_read(&self, f: &str) -> bool {
            f != "ORDERS"
        }
        fn may_decrypt(&self, _: &str, _: u32) -> bool {
            false
        }
        fn present(&self, _: &str, _: u32, _: &[u8], s: &[u8], _: &[u32]) -> Vec<u8> {
            s.to_vec()
        }
        fn audit_read(&self, _: &str, _: &[u8], _: &[u32]) -> bool {
            true
        }
    }
    let e = Env::shop();
    let err = e.run_with(&invoice(), None, &[], &NoOrders).unwrap_err();
    assert!(err.message.contains("query.permission") && err.message.contains("ORDERS"), "{}", err);
    assert!(report::default::default_report(&e.cat.state(), &NoOrders, "ORDERS").is_err());
    assert!(report::default::default_report(&e.cat.state(), &NoOrders, "CUSTOMERS").is_ok());
}

#[test]
fn a_report_with_no_records_still_has_its_headers_and_footers() {
    let e = Env::shop();
    let r = r#"{"webmv":1,"title":"Nothing","data":{"tree":{"verb":"list","file":"ORDERS","where":{"test":{"quant":"any","expr":{"path":["STATUS"]},"op":"=","value":{"string":"NOPE"}}}}},
      "report_header":[{"text":"{title}"}],"breaks":[{"field":"STATUS","footer":[{"text":"never"}]}],"detail":[{"field":"ID"}],
      "report_footer":[{"text":"{count} records, total {sum(AMOUNT)}, mean [{mean(AMOUNT)}]"}]}"#;
    assert_eq!(dump(&e.run(r, None, &[]).unwrap()), ["report-header | Nothing", "report-footer | 0 records, total 0.00, mean []"]);
}

#[test]
fn today_title_and_braces_in_text() {
    let e = Env::shop();
    let r = r#"{"webmv":1,"title":"T","data":{"tree":{"verb":"list","file":"CUSTOMERS","ids":["c1"]}},"detail":[{"text":"{{{title}}} on {today} {NAME|upper} {ID}"}]}"#;
    assert_eq!(dump(&e.run(r, None, &[]).unwrap()), ["detail | {T} on 2026-11-24 ACME TOOLS c1"]);
}

#[test]
fn a_rule_a_border_and_rows_of_a_band() {
    let e = Env::shop();
    let r = r#"{"webmv":1,"title":"T","data":{"tree":{"verb":"list","file":"CUSTOMERS","ids":["c2"]}},"detail":[{"field":"NAME","bold":true,"border":true,"size":14},{"line":true,"row":2},{"field":"REGION","row":3,"align":"center"}]}"#;
    let doc = e.run(r, None, &[]).unwrap();
    let rows = &doc.body[0].rows;
    assert_eq!(rows.len(), 3);
    assert!(rows[0][0].bold && rows[0][0].border && rows[0][0].size == Some(14));
    assert_eq!(rows[1][0].content, Content::Rule);
    assert_eq!(rows[2][0].align.name(), "center");
    assert_eq!(rows[2][0].text(1, 1), "East");
}

#[test]
fn a_break_with_natural_true_breaks_in_natural_order_and_without_it_in_collation_order() {
    let e = Env::shop();
    e.put("CUSTOMERS", &[("c4", rec(&["Room 10", "North"])), ("c5", rec(&["Room 2", "North"])), ("c6", rec(&["Room 9", "North"])), ("c7", rec(&["Room 2", "South"]))]);
    let tree = r#"{"verb":"list","file":"CUSTOMERS","columns":[{"expr":{"path":["NAME"]}}]}"#;
    let make = |flag: &str| format!(r#"{{"webmv":1,"title":"Rooms","data":{{"tree":{}}},"breaks":[{{"field":"NAME"{},"footer":[{{"text":"{{NAME}}"}},{{"aggregate":{{"fn":"count"}}}}]}}]}}"#, tree, flag);
    let natural = dump(&e.run(&make(r#","natural":true"#), None, &[]).unwrap());
    assert_eq!(
        natural,
        ["group-footer | Acme Tools | 1", "group-footer | Blue Fox | 1", "group-footer | Cyan Co | 1", "group-footer | Room 2 | 2", "group-footer | Room 9 | 1", "group-footer | Room 10 | 1"]
    );
    let plain = dump(&e.run(&make(""), None, &[]).unwrap());
    assert_eq!(
        plain,
        ["group-footer | Acme Tools | 1", "group-footer | Blue Fox | 1", "group-footer | Cyan Co | 1", "group-footer | Room 10 | 1", "group-footer | Room 2 | 2", "group-footer | Room 9 | 1"]
    );
    assert_eq!(dump(&e.run(&make(r#","natural":false"#), None, &[]).unwrap()), plain);
}

fn events() -> Env {
    let e = Env::empty();
    e.op(r#"{"op":"create_file","file":"EV"}"#);
    for (i, (n, t)) in [("VISITED", "date"), ("AT", "time"), ("LOGGED", "datetime"), ("OK", "boolean"), ("AMT", "number(2)"), ("SEEN", "date")].iter().enumerate() {
        let shape = if *n == "SEEN" { r#","shape":"multi""# } else { "" };
        e.op(&format!(r#"{{"op":"define_field","file":"EV","name":"{}","pos":{},"type":"{}"{}}}"#, n, i + 1, t, shape));
    }
    e.op(r#"{"op":"define_field","file":"EV","name":"PART","pos":7,"type":"text","natural":true}"#);
    e.put(
        "EV",
        &[
            ("e1", rec(&["20261123", "23000000", "2026112315050050", "1", "7.00", &vm(&["20250102", "20250203"]), "P10"])),
            ("e2", rec(&["20260409", "07050050", "2026040900000000", "0", "1.50", "", "P2"])),
            ("e3", rec(&["11/12/26", "00000001", "", "", "", "", "P9"])),
        ],
    );
    e
}

#[test]
fn csv_writes_dates_times_and_datetimes_in_iso_and_ignores_display_formats() {
    let e = events();
    let r = r##"{"webmv":1,"title":"t","data":{"tree":{"verb":"list","file":"EV","columns":[{"expr":{"path":["VISITED"]}},{"expr":{"path":["AT"]}},{"expr":{"path":["LOGGED"]}},{"expr":{"path":["OK"]}},{"expr":{"path":["AMT"]}},{"expr":{"path":["SEEN"]}}]}},
      "detail":[{"field":"ID"},{"field":"VISITED","format":"dd mmm yyyy"},{"field":"AT"},{"field":"LOGGED"},{"field":"OK"},{"field":"AMT"},{"field":"SEEN"}]}"##;
    let doc = e.run(r, None, &[]).unwrap();
    assert_eq!(
        csv::render(&doc),
        "ID,VISITED,AT,LOGGED,OK,AMT,SEEN\r\n\
e1,2026-11-23,23:00:00,2026-11-23T15:05:00.5Z,true,7.00,2025-01-02; 2025-02-03\r\n\
e2,2026-04-09,07:05:00.5,2026-04-09T00:00:00Z,false,1.50,\r\n\
e3,11/12/26,00:00:00.01,,,,\r\n"
    );
    // the page still shows the display format
    assert!(dump(&doc)[0].contains("23 Nov 2026"), "{:?}", dump(&doc));
}

#[test]
fn a_break_on_a_natural_field_is_natural_with_no_flag() {
    let e = events();
    let make = |flag: &str| format!(r#"{{"webmv":1,"title":"P","data":{{"tree":{{"verb":"list","file":"EV","columns":[{{"expr":{{"path":["PART"]}}}}]}}}},"breaks":[{{"field":"PART"{},"footer":[{{"text":"{{PART}}"}}]}}]}}"#, flag);
    let want = ["group-footer | P2", "group-footer | P9", "group-footer | P10"];
    assert_eq!(dump(&e.run(&make(""), None, &[]).unwrap()), want);
    assert_eq!(dump(&e.run(&make(r#","natural":false"#), None, &[]).unwrap()), want);
}
