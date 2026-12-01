// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Printing (report writer, stage 2): the IPP client against a FAKE CUPS - a listener on the loopback of this test
//! that keeps what it is sent.  Nothing is printed and nothing but 127.0.0.1 is touched.

#[path = "common/fake_ipp.rs"]
mod fake_ipp;

use fake_ipp::{Config, Fake};
use report::doc::*;
use report::ipp::{plan, Client, Endpoint};
use report::model::{Align, PageSetup};
use report::pdf::{self, PdfOpts};

fn client(f: &Fake) -> Client {
    Client::new(Endpoint::parse(&f.addr()).unwrap(), "ann")
}

fn small_doc() -> Doc {
    let c = |t: &str| DCell { content: Content::Text(vec![Piece::Lit(t.into())]), width: 100, align: Align::Left, bold: false, italic: false, border: false, size: None };
    Doc { title: "Invoices".into(), page: PageSetup::default(), page_header: Vec::new(), page_footer: Vec::new(), body: vec![Block { kind: BlockKind::Detail, depth: 0, new_page: false, rows: vec![vec![c("Invoice 1001")], vec![c("Invoice 1002")]] }], table: Grid::default(), notes: Vec::new(), records: 2 }
}

#[test]
fn only_the_loopback_is_reachable_and_a_refusal_happens_before_any_connection() {
    for bad in ["192.168.0.10", "10.1.2.3:631", "cups.example.com", "8.8.8.8:631", "[2001:db8::1]:631", "0.0.0.0"] {
        let e = Endpoint::parse(bad).unwrap_err();
        assert!(e.contains("loopback"), "{}: {}", bad, e);
    }
    // by name and by address the same fake answers
    let f = Fake::start(Config::default());
    for spec in [format!("127.0.0.1:{}", f.port), format!("localhost:{}", f.port), format!("LOCALHOST:{}", f.port)] {
        let c = Client::new(Endpoint::parse(&spec).unwrap(), "ann");
        assert!(c.printer_info("Office").unwrap().accepting, "{}", spec);
    }
}

#[test]
fn a_queue_is_asked_what_it_offers() {
    let f = Fake::start(Config::default());
    let i = client(&f).printer_info("Office").unwrap();
    assert_eq!(i.make_model, "Fake Laser 9000");
    assert!(i.accepting);
    assert_eq!(i.state_word(), "idle");
    assert_eq!(i.copies, Some((1, 99)));
    assert_eq!(i.sides, vec!["one-sided", "two-sided-long-edge", "two-sided-short-edge"]);
    assert_eq!(i.media, vec!["iso_a4_210x297mm", "na_letter_8.5x11in"]);
    assert_eq!(i.media_default, "iso_a4_210x297mm");
    assert_eq!(i.formats, vec!["application/pdf", "image/jpeg"]);
    let r = &f.requests()[0];
    assert_eq!((r.op, r.path.as_str()), (0x000B, "/printers/Office"));
    assert_eq!(r.text("printer-uri").unwrap(), format!("ipp://localhost:{}/printers/Office", f.port));
    assert_eq!(r.text("requesting-user-name").unwrap(), "ann");
    assert_eq!(r.text("attributes-charset").unwrap(), "utf-8");
}

#[test]
fn a_pdf_is_sent_as_a_print_job_with_the_options_and_its_state_is_followed() {
    let out = pdf::render(&small_doc(), &PdfOpts::default()).unwrap();
    let f = Fake::start(Config::default());
    let c = client(&f);
    let info = c.printer_info("Office").unwrap();
    let (opts, notes) = plan(&info, 3, true, false, Some("iso_a4_210x297mm")).unwrap();
    assert!(notes.is_empty());
    let id = c.print_pdf("Office", "Invoices", &out.bytes, &opts).unwrap();
    assert_eq!(id, 41);
    let reqs = f.requests();
    let job = reqs.iter().find(|r| r.op == 0x0002).unwrap();
    assert_eq!(job.path, "/printers/Office");
    assert_eq!(job.text("document-format").unwrap(), "application/pdf");
    assert_eq!(job.text("job-name").unwrap(), "Invoices");
    assert_eq!(job.text("requesting-user-name").unwrap(), "ann");
    assert_eq!(job.int("copies"), Some(3));
    assert_eq!(job.text("sides").unwrap(), "two-sided-long-edge");
    assert_eq!(job.text("media").unwrap(), "iso_a4_210x297mm");
    assert!(job.group_has(0x02, "copies") && job.group_has(0x01, "document-format"), "job attributes are in the job group, the format in the operation group");
    assert_eq!(job.document, out.bytes, "the PDF arrives byte for byte");
    // the job's state: processing, then completed
    let s1 = c.job_status("Office", id).unwrap();
    assert_eq!((s1.state, s1.word(), s1.finished()), (5, "printing", false));
    let s2 = c.job_status("Office", id).unwrap();
    assert_eq!((s2.state, s2.word(), s2.finished()), (9, "done", true));
    assert_eq!(s2.id, 41);
    assert_eq!(s2.sheets, Some(2));
    assert_eq!(s2.describe(), "done: job-completed-successfully");
    let last = f.requests().into_iter().filter(|r| r.op == 0x0009).last().unwrap();
    assert_eq!(last.int("job-id"), Some(41));
    assert!(last.text("requested-attributes").is_some());
}

#[test]
fn what_the_queue_does_not_offer_is_refused_before_anything_is_sent() {
    let f = Fake::start(Config { sides: vec!["one-sided"], copies_max: 5, ..Config::default() });
    let c = client(&f);
    let info = c.printer_info("Office").unwrap();
    assert!(plan(&info, 1, true, false, None).unwrap_err().contains("two-sided-long-edge"));
    assert!(plan(&info, 6, false, false, None).unwrap_err().contains("1 to 5"));
    let (o, n) = plan(&info, 1, false, false, Some("iso_a3_297x420mm")).unwrap();
    assert!(o.media.is_none() && n.len() == 1);
    let off = Fake::start(Config { accepting: false, ..Config::default() });
    let info = client(&off).printer_info("Office").unwrap();
    assert!(plan(&info, 1, false, false, None).unwrap_err().contains("not accepting"));
    assert!(f.requests().iter().all(|r| r.op != 0x0002), "no job was sent");
}

#[test]
fn a_failed_job_is_reported_with_the_printers_reason() {
    let f = Fake::start(Config { job_states: vec![8], job_reasons: "media-empty-error", ..Config::default() });
    let s = client(&f).job_status("Office", 7).unwrap();
    assert_eq!((s.word(), s.finished()), ("failed", true));
    assert_eq!(s.describe(), "failed (aborted): media-empty-error");
    let held = Fake::start(Config { job_states: vec![4], job_reasons: "job-hold-until-specified", ..Config::default() });
    assert_eq!(client(&held).job_status("Office", 7).unwrap().describe(), "queued (held): job-hold-until-specified");
}

#[test]
fn cups_errors_become_messages_not_panics() {
    let f = Fake::start(Config { ipp_status: Some(0x0406), ..Config::default() });
    let e = client(&f).printer_info("Nope").unwrap_err();
    assert!(e.contains("client-error-not-found") && e.contains("the fake refuses"), "{}", e);
    for (status, word) in [(401u16, "refused"), (403, "refused"), (404, "no such queue"), (426, "encrypted"), (500, "HTTP 500")] {
        let f = Fake::start(Config { http_status: Some(status), ..Config::default() });
        let e = client(&f).printer_info("Office").unwrap_err();
        assert!(e.contains(word), "{}: {}", status, e);
    }
}

#[test]
fn a_chunked_reply_is_read() {
    let f = Fake::start(Config { chunked: true, ..Config::default() });
    let i = client(&f).printer_info("Office").unwrap();
    assert_eq!(i.make_model, "Fake Laser 9000");
    assert_eq!(i.sides.len(), 3);
}

#[test]
fn nothing_listening_and_garbage_are_errors() {
    // a port nobody listens on (the listener is dropped at once)
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let e = Client::new(Endpoint::parse(&format!("127.0.0.1:{}", port)).unwrap(), "ann").printer_info("Office").unwrap_err();
    assert!(e.contains("cannot reach CUPS"), "{}", e);
    // a server that answers with something that is not HTTP
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let p = l.local_addr().unwrap().port();
    let h = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut s, _) = l.accept().unwrap();
        let mut b = [0u8; 4096];
        let _ = s.read(&mut b);
        let _ = s.write_all(b"this is not http at all\r\n\r\n");
    });
    let e = Client::new(Endpoint::parse(&format!("127.0.0.1:{}", p)).unwrap(), "ann").printer_info("Office").unwrap_err();
    h.join().unwrap();
    assert!(e.contains("not HTTP"), "{}", e);
}

#[test]
fn a_job_over_the_size_limit_is_refused_before_it_is_sent() {
    let f = Fake::start(Config::default());
    let big = vec![0u8; report::ipp::MAX_JOB + 1];
    let e = client(&f).print_pdf("Office", "x", &big, &report::ipp::JobOpts { copies: 1, ..Default::default() }).unwrap_err();
    assert!(e.contains("MiB"), "{}", e);
    assert!(f.requests().is_empty());
}

#[test]
fn a_landscape_report_asks_for_the_short_edge() {
    let f = Fake::start(Config::default());
    let info = client(&f).printer_info("Office").unwrap();
    let (o, _) = plan(&info, 1, true, true, None).unwrap();
    assert_eq!(o.sides.as_deref(), Some("two-sided-short-edge"));
}

#[test]
fn the_printers_setting_round_trips() {
    use report::printers::*;
    let mut l = Vec::new();
    add(&mut l, "Office_Laser", "office").unwrap();
    assert_eq!(parse(Some(&to_setting(&l))), l);
    assert_eq!(media_name("A4"), Some("iso_a4_210x297mm"));
    assert_eq!(media_name("Letter"), Some("na_letter_8.5x11in"));
}
