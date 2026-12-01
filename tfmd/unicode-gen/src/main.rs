// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `unicode-gen [--ucd DIR] [--out DIR]`: regenerate the tables of the `text` crate.  The default
//! `--ucd` is the Unicode 17.0.0 data pinned in the repository (`thirdparty/unicode/ucd-17.0.0`).

use std::path::PathBuf;

fn main() {
    let mut ucd = unicode_gen::pinned_ucd_dir();
    let mut out = unicode_gen::default_out_dir();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--ucd" => ucd = args.next().map(PathBuf::from).unwrap_or_else(|| usage()),
            "--out" => out = args.next().map(PathBuf::from).unwrap_or_else(|| usage()),
            _ => usage(),
        }
    }
    let outs = match unicode_gen::generate(&ucd) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("unicode-gen: {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = unicode_gen::write_all(&outs, &out) {
        eprintln!("unicode-gen: {e}");
        std::process::exit(1);
    }
    let mut total_bytes = 0;
    let mut total_src = 0;
    for o in &outs {
        let src = o.render().len();
        let bytes: usize = o.sizes.iter().map(|s| s.2).sum();
        println!("{}: {} source bytes, about {} bytes in the binary", o.name, src, bytes);
        for (n, e, b) in &o.sizes {
            println!("    {n}: {e} entries, {b} bytes");
        }
        total_bytes += bytes;
        total_src += src;
    }
    println!("total: {total_src} source bytes, about {total_bytes} bytes in the binary");
}

fn usage() -> ! {
    eprintln!("usage: unicode-gen [--ucd DIR] [--out DIR]");
    std::process::exit(2);
}
