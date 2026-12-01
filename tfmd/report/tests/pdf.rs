// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The PDF renderer (report writer, stage 2): the file's structure read back with plain checks, and - when poppler's
//! `pdfinfo` and `pdftotext` are on the machine - read back by a real PDF reader.  Documents are built by hand, so the
//! checks do not depend on a database; one test runs a real report from a shop database into a PDF.

mod common;

use common::*;
use query::OpenHost;
use report::doc::*;
use report::fonts::Library;
use report::model::{Align, PageSetup};
use report::pdf::{self, PdfOpts};
use report::shape::Shaper;
use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn cell(text: &str, width: u32, align: Align) -> DCell {
    DCell { content: Content::Text(vec![Piece::Lit(text.to_string())]), width, align, bold: false, italic: false, border: false, size: None }
}

fn page_cell(width: u32, align: Align) -> DCell {
    DCell { content: Content::Text(vec![Piece::Lit("Page ".into()), Piece::Page, Piece::Lit(" of ".into()), Piece::Pages]), width, align, bold: false, italic: false, border: false, size: None }
}

fn block(kind: BlockKind, rows: Vec<Row>) -> Block {
    Block { kind, depth: 0, new_page: false, rows }
}

fn doc(page_header: Vec<Row>, page_footer: Vec<Row>, body: Vec<Block>) -> Doc {
    Doc { title: "Test report".into(), page: PageSetup::default(), page_header, page_footer, body, table: Grid::default(), notes: Vec::new(), records: 0 }
}

fn many_rows(n: usize) -> Vec<Row> {
    (1..=n).map(|i| vec![cell(&format!("row{:03}", i), 30, Align::Left), cell(&format!("value {}", i * 7), 70, Align::Right)]).collect()
}

fn scratch(name: &str) -> PathBuf {
    let d = PathBuf::from(format!("/tmp/tfmd-pdf-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

fn have(cmd: &str) -> bool {
    Command::new(cmd).arg("-v").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok()
}

fn poppler() -> bool {
    let ok = have("pdfinfo") && have("pdftotext");
    if !ok {
        eprintln!("poppler-utils is not installed: the checks by a real PDF reader are skipped");
    }
    ok
}

fn pdfinfo(bytes: &[u8], name: &str) -> String {
    let p = scratch(name);
    std::fs::write(&p, bytes).unwrap();
    let o = Command::new("pdfinfo").arg(&p).output().unwrap();
    let _ = std::fs::remove_file(&p);
    assert!(o.status.success(), "pdfinfo refused the file: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// The value of a `Key:   value` line of pdfinfo's output.
fn field(info: &str, key: &str) -> String {
    info.lines().find_map(|l| l.strip_prefix(&format!("{}:", key))).map(|v| v.trim().to_string()).unwrap_or_else(|| panic!("no {} in {}", key, info))
}

fn pdftotext(bytes: &[u8], name: &str, args: &[&str]) -> String {
    let p = scratch(name);
    std::fs::write(&p, bytes).unwrap();
    let o = Command::new("pdftotext").args(args).arg(&p).arg("-").output().unwrap();
    let _ = std::fs::remove_file(&p);
    assert!(o.status.success(), "pdftotext refused the file: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

fn count(hay: &[u8], needle: &str) -> usize {
    hay.windows(needle.len()).filter(|w| *w == needle.as_bytes()).count()
}

#[test]
fn the_file_has_the_structure_of_a_pdf_with_embedded_subset_fonts() {
    let d = doc(vec![vec![cell("Heading", 70, Align::Left), page_cell(30, Align::Right)]], vec![vec![page_cell(100, Align::Center)]], vec![block(BlockKind::Detail, many_rows(120))]);
    let out = pdf::render(&d, &PdfOpts::default()).unwrap();
    let b = &out.bytes;
    assert!(b.starts_with(b"%PDF-1."));
    assert!(b.ends_with(b"%%EOF\n") || b.ends_with(b"%%EOF"));
    assert!(out.pages >= 3, "120 rows must take more than two pages, got {}", out.pages);
    assert!(contains(b, &format!("/Count {}", out.pages)));
    assert_eq!(count(b, "/Type /Page\n") + count(b, "/Type /Page "), out.pages, "one page object for each page");
    assert!(contains(b, "/Subtype /CIDFontType2") && contains(b, "/FontFile2") && contains(b, "/ToUnicode") && contains(b, "/Identity-H"));
    assert!(contains(b, "/Length1"));
    // the font is a SUBSET: far smaller than the full face (Noto Sans Regular is over 500 KB)
    assert!(b.len() < 120_000, "the file is {} bytes: the font was not subset", b.len());
    // no date and no random value: the same document gives the same bytes
    assert_eq!(pdf::render(&d, &PdfOpts::default()).unwrap().bytes, out.bytes);
    // the cross-reference table points at the objects: the byte offset it gives for object 1 starts "1 0 obj"
    let tail = String::from_utf8_lossy(&b[b.len().saturating_sub(300)..]).into_owned();
    let sx: usize = tail.split("startxref").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    assert!(b[sx..].starts_with(b"xref"));
    let table = String::from_utf8_lossy(&b[sx..sx + 400.min(b.len() - sx)]).into_owned();
    let first: usize = table.lines().nth(3).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    assert!(b[first..].starts_with(b"1 0 obj"));
}

/// Every stream of a file: (the dictionary text before it, its raw bytes).
fn streams(b: &[u8]) -> Vec<(String, Vec<u8>)> {
    let find = |from: usize, needle: &[u8]| b[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(s) = find(at, b"stream\n") {
        // "endstream" contains "stream\n" too: a real stream starts after ">>\n"
        if s >= 3 && &b[s - 3..s] == b">>\n" {
            let dict_start = b[..s].windows(5).rposition(|w| w == b" obj\n").map_or(0, |p| p + 5);
            let end = find(s + 7, b"\nendstream").expect("a stream ends");
            out.push((String::from_utf8_lossy(&b[dict_start..s]).into_owned(), b[s + 7..end].to_vec()));
            at = end + 10;
        } else {
            at = s + 7;
        }
    }
    out
}

#[test]
fn the_streams_are_deflated_and_inflate_to_what_the_pages_say() {
    let d = doc(vec![vec![cell("Heading", 70, Align::Left), page_cell(30, Align::Right)]], vec![vec![page_cell(100, Align::Center)]], vec![block(BlockKind::Detail, many_rows(120))]);
    let out = pdf::render(&d, &PdfOpts::default()).unwrap();
    let all = streams(&out.bytes);
    // the pages' content, the fonts and their ToUnicode maps: every one is a FlateDecode stream
    assert!(all.len() >= out.pages + 2, "{} streams for {} pages", all.len(), out.pages);
    for (dict, raw) in &all {
        assert!(dict.contains("/Filter /FlateDecode"), "a stream that is not deflated: {}", dict);
        let plain = miniz_oxide::inflate::decompress_to_vec_zlib(raw).unwrap_or_else(|e| panic!("does not inflate ({:?}): {}", e, dict));
        assert!(!plain.is_empty());
        if dict.contains("/Length1") {
            // a TrueType file: its table directory starts with the version 0x00010000, and Length1 is its size once inflated
            assert_eq!(&plain[..4], &[0, 1, 0, 0]);
            let l1: usize = dict.split("/Length1 ").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
            assert_eq!(l1, plain.len(), "Length1 is the size of the font once inflated");
        }
    }
    // the page contents are drawing operators with the text of the rows
    let pages: Vec<String> = all.iter().filter_map(|(_, raw)| miniz_oxide::inflate::decompress_to_vec_zlib(raw).ok()).map(|p| String::from_utf8_lossy(&p).into_owned()).filter(|t| t.contains(" Tf") && t.contains("BT")).collect();
    assert_eq!(pages.len(), out.pages, "one content stream for each page");
    // deflating made it smaller than the sum of its parts, and the bytes are still the same every time
    let inflated: usize = all.iter().map(|(_, raw)| miniz_oxide::inflate::decompress_to_vec_zlib(raw).unwrap().len()).sum();
    let packed: usize = all.iter().map(|(_, raw)| raw.len()).sum();
    assert!(packed < inflated, "{} packed, {} plain", packed, inflated);
    assert_eq!(pdf::render(&d, &PdfOpts::default()).unwrap().bytes, out.bytes);
}

#[test]
fn a_real_pdf_reader_opens_it_with_the_page_numbers_and_the_text() {
    if !poppler() {
        return;
    }
    let d = doc(vec![vec![cell("Heading", 70, Align::Left), page_cell(30, Align::Right)]], vec![vec![page_cell(100, Align::Center)]], vec![block(BlockKind::Detail, many_rows(120))]);
    let out = pdf::render(&d, &PdfOpts::default()).unwrap();
    let info = pdfinfo(&out.bytes, "a.pdf");
    assert_eq!(field(&info, "Pages"), out.pages.to_string());
    assert!(field(&info, "Page size").contains("A4"), "{}", info);
    assert_eq!(field(&info, "Title"), "Test report");
    let t = pdftotext(&out.bytes, "a2.pdf", &["-layout"]);
    for i in 1..=out.pages {
        assert!(t.contains(&format!("Page {} of {}", i, out.pages)), "page {} of {} is missing:\n{}", i, out.pages, &t[..t.len().min(400)]);
    }
    assert!(t.contains("row001") && t.contains("row120") && t.contains("value 840"));
    // the header repeats on every page
    assert_eq!(t.matches("Heading").count(), out.pages);
}

#[test]
fn page_sizes_and_orientation() {
    let mut d = doc(Vec::new(), Vec::new(), vec![block(BlockKind::Detail, many_rows(3))]);
    for (size, land, want) in [("A4", false, "595.28 x 841.89"), ("A4", true, "841.89 x 595.28"), ("Letter", false, "612 x 792"), ("Legal", true, "1008 x 612"), ("A3", false, "841.89 x 1190.55"), ("A5", false, "419.53 x 595.28")] {
        d.page = PageSetup { size: size.into(), landscape: land, margin: 15 };
        let out = pdf::render(&d, &PdfOpts::default()).unwrap();
        assert_eq!(out.pages, 1);
        if poppler() {
            let info = pdfinfo(&out.bytes, "size.pdf");
            assert!(field(&info, "Page size").starts_with(&format!("{} pts", want)), "{} {}: {}", size, land, info);
        }
    }
    d.page.margin = 120;
    assert!(pdf::render(&d, &PdfOpts::default()).unwrap_err().contains("margin"));
}

#[test]
fn accents_ligatures_and_a_long_text_wrapped_by_measured_width() {
    if !poppler() {
        return;
    }
    let long = "The quick brown fox jumps over the lazy dog while the office staff certify the official affinity of five fluffy waffles and a Crème brûlée from Zürich";
    let rows: Vec<Row> = vec![
        vec![cell("Crème brûlée, naïve café, Zoë, Ångström, façade", 100, Align::Left)],
        vec![cell("office official affinity fluffy waffle fi fl ffi", 100, Align::Left)],
        vec![cell(long, 25, Align::Left), cell("beside", 75, Align::Left)],
    ];
    let d = doc(Vec::new(), Vec::new(), vec![block(BlockKind::Detail, rows)]);
    let out = pdf::render(&d, &PdfOpts::default()).unwrap();
    let t = pdftotext(&out.bytes, "acc.pdf", &["-layout"]);
    assert!(t.contains("Crème brûlée, naïve café, Zoë, Ångström, façade"), "{}", t);
    assert!(t.contains("office official affinity fluffy waffle fi fl ffi"), "{}", t);
    // the 25% cell is about 130 points wide: the text wraps into several lines, none longer than the cell allows
    let lines: Vec<&str> = t.lines().filter(|l| l.contains("beside") || l.contains("fox") || l.contains("Zürich") || l.contains("waffles") || l.contains("lazy")).collect();
    assert!(lines.len() >= 3, "{}", t);
    let first = t.lines().find(|l| l.contains("beside")).unwrap();
    assert!(first.find("beside").unwrap() > 15, "the second cell starts to the right of the first: {}", first);
    let words: Vec<&str> = long.split(' ').collect();
    let flat = t.replace('\n', " ");
    for w in words {
        assert!(flat.contains(w), "{} is missing from {}", w, t);
    }
    let text_lines = t.lines().filter(|l| !l.trim().is_empty()).count();
    assert!(text_lines >= 7, "the long text must wrap into at least five lines, got {} lines:\n{}", text_lines, t);
}

#[test]
fn alignment_puts_the_text_at_the_left_the_middle_and_the_right() {
    if !poppler() {
        return;
    }
    let d = doc(Vec::new(), Vec::new(), vec![block(BlockKind::Detail, vec![vec![cell("LEFTWORD", 100, Align::Left)], vec![cell("CENTERWORD", 100, Align::Center)], vec![cell("RIGHTWORD", 100, Align::Right)]])]);
    let out = pdf::render(&d, &PdfOpts::default()).unwrap();
    let bbox = pdftotext(&out.bytes, "al.pdf", &["-bbox"]);
    let find = |w: &str| -> (f32, f32) {
        let l = bbox.lines().find(|l| l.contains(&format!(">{}<", w))).unwrap_or_else(|| panic!("{} not in {}", w, bbox));
        let g = |k: &str| -> f32 { l.split(&format!("{}=\"", k)).nth(1).unwrap().split('"').next().unwrap().parse().unwrap() };
        (g("xMin"), g("xMax"))
    };
    let margin = 15.0 * 72.0 / 25.4;
    let (lo, _) = find("LEFTWORD");
    assert!((lo - margin).abs() < 1.5, "left word starts at {} not {}", lo, margin);
    let (_, hi) = find("RIGHTWORD");
    assert!((hi - (595.28 - margin)).abs() < 1.5, "right word ends at {} not {}", hi, 595.28 - margin);
    let (a, b) = find("CENTERWORD");
    assert!(((a + b) / 2.0 - 595.28 / 2.0).abs() < 1.5, "centre word is centred at {}", (a + b) / 2.0);
}

#[test]
fn bands_new_pages_borders_rules_and_sizes_do_not_break_the_file() {
    let mut bold = cell("Bold heading", 50, Align::Left);
    bold.bold = true;
    bold.size = Some(16);
    let mut ital = cell("Italic boxed", 50, Align::Right);
    ital.italic = true;
    ital.border = true;
    let rule = DCell { content: Content::Rule, width: 100, align: Align::Left, bold: false, italic: false, border: false, size: None };
    let mut second = block(BlockKind::GroupHeader, vec![vec![cell("Second group", 100, Align::Left)]]);
    second.new_page = true;
    let d = doc(Vec::new(), vec![vec![page_cell(100, Align::Right)]], vec![block(BlockKind::ReportHeader, vec![vec![bold, ital], vec![rule]]), block(BlockKind::Detail, many_rows(5)), second, block(BlockKind::Detail, many_rows(5))]);
    let out = pdf::render(&d, &PdfOpts::default()).unwrap();
    assert_eq!(out.pages, 2, "the second group asked for a new page");
    assert!(contains(&out.bytes, "/BaseFont /"));
    // bold and italic are separate faces
    assert!(count(&out.bytes, "/Subtype /CIDFontType2") >= 3, "regular, bold and italic faces are embedded");
    if poppler() {
        let t = pdftotext(&out.bytes, "b.pdf", &["-layout"]);
        assert!(t.contains("Bold heading") && t.contains("Italic boxed") && t.contains("Second group") && t.contains("Page 2 of 2"));
        let info = pdfinfo(&out.bytes, "b2.pdf");
        assert_eq!(field(&info, "Pages"), "2");
    }
}

#[test]
fn a_header_band_stays_with_the_first_row_after_it() {
    // the body area holds about 60 rows of 13 points; put the group header where only it would fit on the page
    let rows = many_rows(55);
    let head = block(BlockKind::GroupHeader, vec![vec![cell("GROUPHEAD", 100, Align::Left)]]);
    let d = doc(Vec::new(), Vec::new(), vec![block(BlockKind::Detail, rows), head, block(BlockKind::Detail, many_rows(3))]);
    let out = pdf::render(&d, &PdfOpts::default()).unwrap();
    if poppler() {
        let t = pdftotext(&out.bytes, "keep.pdf", &["-layout"]);
        let pages: Vec<&str> = t.split('\u{c}').collect();
        let with_head = pages.iter().position(|p| p.contains("GROUPHEAD")).unwrap();
        assert!(pages[with_head].contains("row001"), "the header is on the page of the rows after it");
        assert!(out.pages >= 2);
    }
}

#[test]
fn a_family_that_is_not_on_the_machine_is_replaced_and_a_note_says_so() {
    let d = doc(Vec::new(), Vec::new(), vec![block(BlockKind::Detail, many_rows(2))]);
    let out = pdf::render(&d, &PdfOpts { family: "No Such Family Anywhere".into(), font_dirs: Vec::new() }).unwrap();
    assert!(out.notes.iter().any(|n| n.contains("No Such Family Anywhere")), "{:?}", out.notes);
    assert!(out.bytes.starts_with(b"%PDF-"));
}

fn shaper_for<'a>(lib: &'a mut Library, text: &str) -> (Vec<usize>, BTreeSet<char>) {
    let chars: BTreeSet<char> = text.chars().collect();
    (lib.chain("Noto Sans", 0, &chars).unwrap(), chars)
}

fn visual(text: &str) -> String {
    let mut lib = Library::new(&[]);
    let (chain, _) = shaper_for(&mut lib, text);
    let datas: Vec<&[u8]> = lib.files.iter().map(|f| f.data.as_slice()).collect();
    let mut sh = Shaper::new(&datas, [chain, vec![], vec![], vec![]]);
    sh.shape(text, 0, None).glyphs.iter().map(|g| g.text.as_str()).collect()
}

#[test]
fn right_to_left_text_is_put_in_visual_order_and_arabic_is_joined() {
    // a left-to-right paragraph with a Hebrew word: the word is reversed, the rest stays
    assert_eq!(visual("abc \u{5d0}\u{5d1}\u{5d2}"), "abc \u{5d2}\u{5d1}\u{5d0}");
    // a right-to-left paragraph with a Latin word: the Latin word goes to the left, unreversed
    assert_eq!(visual("\u{5d0}\u{5d1}\u{5d2} abc"), "abc \u{5d2}\u{5d1}\u{5d0}");
    // digits after Hebrew letters stay in reading order
    assert_eq!(visual("\u{5d0}\u{5d1} 123"), "123 \u{5d1}\u{5d0}");
    // Arabic letters take their joined forms: the glyphs are not the isolated ones the cmap gives
    let text = "\u{645}\u{631}\u{62d}\u{628}\u{627}";
    let mut lib = Library::new(&[]);
    let (chain, chars) = shaper_for(&mut lib, text);
    let datas: Vec<&[u8]> = lib.files.iter().map(|f| f.data.as_slice()).collect();
    let mut sh = Shaper::new(&datas, [chain, vec![], vec![], vec![]]);
    let s = sh.shape(text, 0, None);
    let used: BTreeSet<usize> = s.glyphs.iter().map(|g| g.font).collect();
    assert_eq!(used.len(), 1);
    let face = sh.face(*used.iter().next().unwrap()).unwrap();
    let nominal: BTreeSet<u16> = chars.iter().filter_map(|c| face.glyph_index(*c)).map(|g| g.0).collect();
    let got: BTreeSet<u16> = s.glyphs.iter().map(|g| g.gid).collect();
    assert_ne!(nominal, got, "joined forms differ from the isolated glyphs");
    assert!(s.width > 0.0);
}

#[test]
fn a_page_with_arabic_hebrew_and_latin_is_a_valid_pdf() {
    let d = doc(Vec::new(), Vec::new(), vec![block(BlockKind::Detail, vec![vec![cell("\u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645}", 50, Align::Right), cell("\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd} hello 2026", 50, Align::Left)]])]);
    let out = pdf::render(&d, &PdfOpts::default()).unwrap();
    assert_eq!(out.pages, 1);
    if poppler() {
        let t = pdftotext(&out.bytes, "rtl.pdf", &[]);
        // every letter is there (the reader may put the words in either order)
        for c in "\u{645}\u{631}\u{62d}\u{628}\u{627}\u{5e9}\u{5dc}\u{5d5}\u{5dd}hello2026".chars() {
            assert!(t.contains(c), "{:?} is missing from {:?}", c, t);
        }
        pdfinfo(&out.bytes, "rtl2.pdf");
    }
}

#[test]
fn a_real_report_from_a_database_becomes_a_pdf() {
    let e = Env::shop();
    let d = e.default_doc("CUSTOMERS", &OpenHost);
    let out = pdf::render(&d, &PdfOpts::default()).unwrap();
    assert!(out.pages >= 1);
    if poppler() {
        let t = pdftotext(&out.bytes, "shop.pdf", &["-layout"]);
        assert!(t.contains("Acme Tools") && t.contains("Blue Fox") && t.contains("Cyan Co"), "{}", t);
    }
    // a PDF can be written to a pipe-like reader unchanged
    let mut sink = Vec::new();
    sink.write_all(&out.bytes).unwrap();
    assert_eq!(sink, out.bytes);
}
