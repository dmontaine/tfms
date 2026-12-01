// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A fake CUPS on the loopback, for trying `tfmd report print` without a printer: `cargo run -p report --example fake_cups`.
//! It prints its address, keeps the documents it is sent in memory (nothing reaches a printer or the disk) and answers
//! the three IPP operations the client uses.  A job shows as printing on the first status question and done on the second.
//! Stop it with Ctrl-C.

#[path = "../tests/common/fake_ipp.rs"]
mod fake_ipp;

fn main() {
    let f = fake_ipp::Fake::start(fake_ipp::Config::default());
    println!("fake CUPS listening on {}", f.addr());
    let mut seen = 0;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        for r in f.requests().iter().skip(seen) {
            let what = match r.op {
                0x0002 => format!("Print-Job, {} bytes of {}, copies {:?}, sides {:?}", r.document.len(), r.text("document-format").unwrap_or_default(), r.int("copies"), r.text("sides")),
                0x0009 => format!("Get-Job-Attributes, job {:?}", r.int("job-id")),
                0x000B => "Get-Printer-Attributes".to_string(),
                o => format!("operation {:#06x}", o),
            };
            println!("{} {} by {}", r.path, what, r.text("requesting-user-name").unwrap_or_default());
        }
        seen = f.requests().len();
    }
}
