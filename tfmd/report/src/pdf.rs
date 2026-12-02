// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The PDF renderer: the same laid-out [`Doc`] the HTML and text renderers read, put on pages.
//!
//! * Page size (A3, A4, A5, Letter, Legal), orientation and margin come from the report's page setup.  The page header
//!   and footer rows repeat on every page with the real "Page N of M"; the body flows between them.  A row never
//!   splits across pages (one taller than a page is placed whole and runs off the page), a block that asks for a new
//!   page starts one, and the last row of a header band stays with the first row after it.
//! * Cells are laid out in the percentage widths of the report, 6 points apart; text is wrapped by MEASURED width
//!   (shaped, not counted), a word wider than its cell is broken between grapheme clusters, a `\n` ends a line.
//!   Alignment is the cell's.  A bordered cell is a box 0.5 points thick; a rule is a line across the cell.
//! * Text is shaped with rustybuzz ([`crate::shape`]: accents, ligatures, Arabic joining, right-to-left runs) and the
//!   fonts are EMBEDDED as subsets (subsetter): one CID font for each face used, only the glyphs of the report, with
//!   a ToUnicode map so the text can be searched and copied.  Fonts are found on the machine ([`crate::fonts`]).
//! * The file carries no date or random value: the same report with the same fonts gives the same bytes.  The content
//!   streams, the font files and the ToUnicode maps are deflated (`/Filter /FlateDecode`, `miniz_oxide`).

use crate::chart::{Anchor, Shape};
use crate::doc::*;
use crate::fonts::{style_of, Library, DEFAULT_FAMILY};
use crate::model::{Align, PageSetup};
use crate::shape::{paragraph_rtl, Shaper, G};
use pdf_writer::types::{CidFontType, FontFlags, SystemInfo, UnicodeCmap};
use pdf_writer::{Content as Stream, Filter, Finish, Name, Pdf, Rect, Ref, Str, TextStr};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use subsetter::GlyphRemapper;

const GAP: f32 = 6.0;
const BASE_SIZE: f32 = 10.0;
const LINE_FACTOR: f32 = 1.3;
const BASELINE_FACTOR: f32 = 0.98;
const PAD_X: f32 = 3.0;
const PAD_Y: f32 = 2.0;
const RULE_HEIGHT: f32 = 8.0;
const BAND_GAP: f32 = 6.0;
/// Page numbers the heights of the page header and footer are measured with.
const MEASURE_PAGES: usize = 9999;

#[derive(Debug, Clone)]
pub struct PdfOpts {
    /// The font family (default Noto Sans); a family that is not on the machine is replaced, and a note says so.
    pub family: String,
    /// Directories searched for fonts before the system's.
    pub font_dirs: Vec<PathBuf>,
}

impl Default for PdfOpts {
    fn default() -> PdfOpts {
        PdfOpts { family: DEFAULT_FAMILY.to_string(), font_dirs: Vec::new() }
    }
}

#[derive(Debug, Clone)]
pub struct PdfOut {
    pub bytes: Vec<u8>,
    pub pages: usize,
    /// What the person running the report should know (a font that stood in for another).
    pub notes: Vec<String>,
}

/// The size of a page in points, orientation applied.
pub fn page_points(p: &PageSetup) -> (f32, f32) {
    let (w, h) = match p.size.as_str() {
        "A3" => (841.89, 1190.55),
        "A5" => (419.53, 595.28),
        "Letter" => (612.0, 792.0),
        "Legal" => (612.0, 1008.0),
        _ => (595.28, 841.89),
    };
    if p.landscape {
        (h, w)
    } else {
        (w, h)
    }
}

enum Part {
    Glyphs { font: usize, size: f32, x: f32, y: f32, glyphs: Vec<G> },
    Hline { x1: f32, x2: f32, y: f32 },
    Box { x: f32, y: f32, w: f32, h: f32 },
    /// A path of a chart: points from the top of the row, an optional fill and an optional stroke (colour, width).
    Poly { pts: Vec<(f32, f32)>, closed: bool, fill: Option<Rgb>, stroke: Option<(Rgb, f32)> },
}

type Rgb = (u8, u8, u8);

struct RowL {
    height: f32,
    parts: Vec<Part>,
}

/// A part put on a page: absolute PDF coordinates (origin bottom left).
enum Op {
    Text { font: usize, size: f32, x: f32, y: f32, glyphs: Vec<G> },
    Line { x1: f32, y1: f32, x2: f32, y2: f32 },
    Rect { x: f32, y: f32, w: f32, h: f32 },
    Poly { pts: Vec<(f32, f32)>, closed: bool, fill: Option<Rgb>, stroke: Option<(Rgb, f32)> },
}

struct Item {
    row: RowL,
    np: bool,
    keep_next: bool,
}

/// A stream's bytes as a zlib (`/FlateDecode`) stream.  `miniz_oxide` gives the same bytes for the same input
/// and level, so a report is still the same file every time.
fn deflate(bytes: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(bytes, 6)
}

/// Cuts a text into the lines of a cell `width` points wide.
fn wrap(sh: &mut Shaper, text: &str, style: usize, size: f32, width: f32, rtl: bool) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for para in text.replace('\r', "").split('\n') {
        // tokens: (text, is_space); a wide character (CJK) is a token of its own, so a line may end after it
        let mut toks: Vec<(String, bool)> = Vec::new();
        for c in para.chars() {
            let sp = c.is_whitespace() || c.is_control();
            let wide = text::width::char_width(c) == 2;
            let c = if c.is_control() { ' ' } else { c };
            match toks.last_mut() {
                Some((t, s)) if *s == sp && !wide && !(t.chars().last().is_some_and(|l| text::width::char_width(l) == 2)) => t.push(c),
                _ => toks.push((c.to_string(), sp)),
            }
        }
        let mut cur = String::new();
        let mut cur_w = 0.0f32;
        let mut pending: Option<String> = None;
        let first_in_para = lines.len();
        let mut started = false;
        for (t, sp) in toks {
            if sp {
                pending = Some(t);
                continue;
            }
            let ww = sh.width(&t, style, size, Some(rtl));
            let (sp_text, sp_w) = match &pending {
                Some(s) if !cur.is_empty() || (!started && lines.len() == first_in_para) => (s.clone(), sh.width(s, style, size, Some(rtl))),
                _ => (String::new(), 0.0),
            };
            pending = None;
            started = true;
            if cur.is_empty() || cur_w + sp_w + ww <= width {
                cur.push_str(&sp_text);
                cur.push_str(&t);
                cur_w += sp_w + ww;
                if cur_w <= width {
                    continue;
                }
            } else {
                lines.push(std::mem::take(&mut cur));
                cur.push_str(&t);
                cur_w = ww;
                if cur_w <= width {
                    continue;
                }
            }
            // a word wider than the cell: break it between grapheme clusters
            let word = std::mem::take(&mut cur);
            let lead: String = word.chars().take_while(|c| c.is_whitespace()).collect();
            let mut piece = lead.clone();
            for g in text::grapheme::graphemes(&word[lead.len()..]) {
                let mut trial = piece.clone();
                trial.push_str(g);
                if piece.trim().is_empty() || sh.width(&trial, style, size, Some(rtl)) <= width {
                    piece = trial;
                } else {
                    lines.push(std::mem::take(&mut piece));
                    piece = g.to_string();
                }
            }
            cur_w = sh.width(&piece, style, size, Some(rtl));
            cur = piece;
        }
        lines.push(cur);
    }
    lines
}

fn layout_row(sh: &mut Shaper, row: &Row, page: usize, pages: usize, width: f32) -> RowL {
    let n = row.len();
    if n == 0 {
        return RowL { height: 0.0, parts: Vec::new() };
    }
    let avail = (width - GAP * (n as f32 - 1.0)).max(n as f32);
    let total: f32 = row.iter().map(|c| c.width as f32).sum::<f32>().max(1.0);
    let scale = if total > 100.0 { 100.0 / total } else { 1.0 };
    let mut parts: Vec<Part> = Vec::new();
    let mut boxes: Vec<(f32, f32)> = Vec::new();
    let mut x = 0.0f32;
    let mut height = 0.0f32;
    for c in row {
        let w = (avail * c.width as f32 / 100.0 * scale).max(1.0);
        let size = c.size.map_or(BASE_SIZE, |s| (s as f32).clamp(4.0, 72.0));
        let lh = size * LINE_FACTOR;
        let pad_x = if c.border { PAD_X } else { 0.0 };
        let pad_y = if c.border { PAD_Y } else { 0.0 };
        let ch: f32;
        match &c.content {
            Content::Rule => {
                ch = RULE_HEIGHT;
                parts.push(Part::Hline { x1: x, x2: x + w, y: RULE_HEIGHT / 2.0 });
            }
            Content::Chart(chart) => {
                // the chart's shapes scaled into the cell, centred; its labels are real text (shaped, in the text layer)
                let s = (w / chart.width).min(1.15);
                let ox = x + ((w - chart.width * s) / 2.0).max(0.0);
                ch = chart.height * s;
                for shape in &chart.shapes {
                    match shape {
                        Shape::Line { x1, y1, x2, y2, paint, width } => parts.push(Part::Poly { pts: vec![(ox + x1 * s, y1 * s), (ox + x2 * s, y2 * s)], closed: false, fill: None, stroke: Some((paint.rgb(), (width * s).max(0.3))) }),
                        Shape::Rect { x: rx, y: ry, w: rw, h: rh, fill } => {
                            let (x1, y1, x2, y2) = (ox + rx * s, ry * s, ox + (rx + rw) * s, (ry + rh) * s);
                            parts.push(Part::Poly { pts: vec![(x1, y1), (x2, y1), (x2, y2), (x1, y2)], closed: true, fill: Some(fill.rgb()), stroke: None });
                        }
                        Shape::Poly { pts, closed, fill, stroke } => parts.push(Part::Poly { pts: pts.iter().map(|(px, py)| (ox + px * s, py * s)).collect(), closed: *closed, fill: fill.map(|p| p.rgb()), stroke: stroke.map(|(p, sw)| (p.rgb(), (sw * s).max(0.3))) }),
                        Shape::Text { x: tx, y: ty, size: tsize, anchor, bold, text } => {
                            let style = style_of(*bold, false);
                            let fs = tsize * s;
                            let rtl = paragraph_rtl(text);
                            let sd = sh.shape(text, style, Some(rtl));
                            let lw = sd.width * fs / 1000.0;
                            let start = match anchor {
                                Anchor::Start => 0.0,
                                Anchor::Middle => lw / 2.0,
                                Anchor::End => lw,
                            };
                            let mut pen = ox + tx * s - start;
                            let y = ty * s;
                            let mut k = 0;
                            while k < sd.glyphs.len() {
                                let f = sd.glyphs[k].font;
                                let mut e = k;
                                let mut run_w = 0.0;
                                while e < sd.glyphs.len() && sd.glyphs[e].font == f {
                                    run_w += sd.glyphs[e].adv;
                                    e += 1;
                                }
                                parts.push(Part::Glyphs { font: f, size: fs, x: pen, y, glyphs: sd.glyphs[k..e].to_vec() });
                                pen += run_w * fs / 1000.0;
                                k = e;
                            }
                        }
                    }
                }
            }
            Content::Text(_) => {
                let t = c.text(page, pages);
                let style = style_of(c.bold, c.italic);
                let rtl = paragraph_rtl(&t);
                let inner = (w - 2.0 * pad_x).max(1.0);
                let lines = wrap(sh, &t, style, size, inner, rtl);
                ch = lines.len().max(1) as f32 * lh + 2.0 * pad_y;
                for (i, l) in lines.iter().enumerate() {
                    if l.trim().is_empty() {
                        continue;
                    }
                    let sd = sh.shape(l.trim_end(), style, Some(rtl));
                    let lw = sd.width * size / 1000.0;
                    let off = match c.align {
                        Align::Left => 0.0,
                        Align::Right => (inner - lw).max(0.0),
                        Align::Center => ((inner - lw) / 2.0).max(0.0),
                    };
                    // glyphs of one font stay together so the writer can show them in one string
                    let mut pen = x + pad_x + off;
                    let y = pad_y + i as f32 * lh + size * BASELINE_FACTOR;
                    let mut k = 0;
                    while k < sd.glyphs.len() {
                        let f = sd.glyphs[k].font;
                        let mut e = k;
                        let mut run_w = 0.0;
                        while e < sd.glyphs.len() && sd.glyphs[e].font == f {
                            run_w += sd.glyphs[e].adv;
                            e += 1;
                        }
                        parts.push(Part::Glyphs { font: f, size, x: pen, y, glyphs: sd.glyphs[k..e].to_vec() });
                        pen += run_w * size / 1000.0;
                        k = e;
                    }
                }
            }
        }
        if c.border {
            boxes.push((x, w));
        }
        height = height.max(ch);
        x += w + GAP;
    }
    for (bx, bw) in boxes {
        parts.push(Part::Box { x: bx, y: 0.0, w: bw, h: height });
    }
    RowL { height, parts }
}

fn rows_height(rows: &[RowL]) -> f32 {
    rows.iter().map(|r| r.height).sum()
}

struct FontUse {
    remap: GlyphRemapper,
    unicode: BTreeMap<u16, String>,
}

struct Placer {
    uses: BTreeMap<usize, FontUse>,
}

impl Placer {
    fn place(&mut self, row: &RowL, x0: f32, top: f32, ops: &mut Vec<Op>, fonts: &mut BTreeSet<usize>) {
        for p in &row.parts {
            match p {
                Part::Glyphs { font, size, x, y, glyphs } => {
                    let u = self.uses.entry(*font).or_insert_with(|| FontUse { remap: GlyphRemapper::new(), unicode: BTreeMap::new() });
                    for g in glyphs {
                        u.remap.remap(g.gid);
                        if !g.text.is_empty() {
                            u.unicode.entry(g.gid).or_insert_with(|| g.text.clone());
                        }
                    }
                    fonts.insert(*font);
                    ops.push(Op::Text { font: *font, size: *size, x: x0 + x, y: top - y, glyphs: glyphs.clone() });
                }
                Part::Hline { x1, x2, y } => ops.push(Op::Line { x1: x0 + x1, y1: top - y, x2: x0 + x2, y2: top - y }),
                Part::Box { x, y, w, h } => ops.push(Op::Rect { x: x0 + x, y: top - y - h, w: *w, h: *h }),
                Part::Poly { pts, closed, fill, stroke } => ops.push(Op::Poly { pts: pts.iter().map(|(px, py)| (x0 + px, top - py)).collect(), closed: *closed, fill: *fill, stroke: *stroke }),
            }
        }
    }
}

fn gid_bytes(buf: &mut Vec<u8>, gid: u16) {
    buf.extend_from_slice(&gid.to_be_bytes());
}

fn emit_text(c: &mut Stream, sh: &Shaper, placer: &Placer, font: usize, size: f32, x: f32, y: f32, glyphs: &[G]) {
    let name = format!("F{}", font);
    let remap = &placer.uses[&font].remap;
    let face = sh.face(font);
    let upem = face.map_or(1000.0, |f| f.units_per_em() as f32);
    let default_w = |gid: u16| -> f32 { face.and_then(|f| f.glyph_hor_advance(ttf_parser::GlyphId(gid))).map_or(0.0, |a| a as f32 * 1000.0 / upem) };
    c.begin_text();
    c.set_font(Name(name.as_bytes()), size);
    let mut pen = x;
    let mut i = 0;
    while i < glyphs.len() {
        let g = &glyphs[i];
        if g.xo != 0.0 || g.yo != 0.0 {
            c.set_text_matrix([1.0, 0.0, 0.0, 1.0, pen + g.xo * size / 1000.0, y + g.yo * size / 1000.0]);
            let mut b = Vec::new();
            gid_bytes(&mut b, remap.get(g.gid).unwrap_or(0));
            c.show(Str(&b));
            pen += g.adv * size / 1000.0;
            i += 1;
            continue;
        }
        let start = i;
        while i < glyphs.len() && glyphs[i].xo == 0.0 && glyphs[i].yo == 0.0 {
            i += 1;
        }
        c.set_text_matrix([1.0, 0.0, 0.0, 1.0, pen, y]);
        {
            let mut sp = c.show_positioned();
            let mut it = sp.items();
            let mut buf: Vec<u8> = Vec::new();
            for g in &glyphs[start..i] {
                gid_bytes(&mut buf, remap.get(g.gid).unwrap_or(0));
                let d = default_w(g.gid) - g.adv;
                if d.abs() > 0.05 {
                    it.show(Str(&buf));
                    buf.clear();
                    it.adjust(d);
                }
                pen += g.adv * size / 1000.0;
            }
            if !buf.is_empty() {
                it.show(Str(&buf));
            }
        }
    }
    c.end_text();
}

fn tag_of(n: usize) -> String {
    let mut n = n + 1;
    let mut s = Vec::new();
    for _ in 0..6 {
        s.push(b'A' + (n % 26) as u8);
        n /= 26;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

fn ps_name(face: &ttf_parser::Face) -> String {
    let n = face.names().into_iter().find(|n| n.name_id == ttf_parser::name_id::POST_SCRIPT_NAME).and_then(|n| n.to_string()).unwrap_or_default();
    let clean: String = n.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    if clean.is_empty() {
        "Font".to_string()
    } else {
        clean
    }
}

struct FontRefs {
    type0: Ref,
}

fn write_font(pdf: &mut Pdf, next: &mut i32, lib: &Library, sh: &Shaper, idx: usize, u: &FontUse) -> Result<FontRefs, String> {
    let mut alloc = || {
        let r = Ref::new(*next);
        *next += 1;
        r
    };
    let (type0, cid, desc, file, tounicode) = (alloc(), alloc(), alloc(), alloc(), alloc());
    let lf = &lib.files[idx];
    let sub = subsetter::subset(&lf.data, 0, &u.remap).map_err(|e| format!("the font {} could not be subset: {}", lf.path.display(), e))?;
    let cff = sub.starts_with(b"OTTO");
    let face = sh.face(idx).ok_or_else(|| format!("the font {} cannot be read", lf.path.display()))?;
    let upem = face.units_per_em() as f32;
    let k = 1000.0 / upem;
    let mut ps = ps_name(face);
    if ps == "Font" {
        // a font with no Unicode PostScript name: the file's name stands in
        let stem: String = lf.path.file_stem().and_then(|s| s.to_str()).unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        if !stem.is_empty() {
            ps = stem;
        }
    }
    let base = format!("{}+{}", tag_of(idx), ps);
    let widths: Vec<f32> = u.remap.remapped_gids().map(|g| face.glyph_hor_advance(ttf_parser::GlyphId(g)).map_or(0.0, |a| a as f32 * k)).collect();

    let mut t0 = pdf.type0_font(type0);
    t0.base_font(Name(base.as_bytes())).encoding_predefined(Name(b"Identity-H")).descendant_font(cid).to_unicode(tounicode);
    t0.finish();

    let mut cf = pdf.cid_font(cid);
    cf.subtype(if cff { CidFontType::Type0 } else { CidFontType::Type2 });
    cf.base_font(Name(base.as_bytes()));
    cf.system_info(SystemInfo { registry: Str(b"Adobe"), ordering: Str(b"Identity"), supplement: 0 });
    cf.font_descriptor(desc);
    cf.default_width(0.0);
    cf.widths().consecutive(0, widths);
    if !cff {
        cf.cid_to_gid_map_predefined(Name(b"Identity"));
    }
    cf.finish();

    let bb = face.global_bounding_box();
    let mut flags = FontFlags::NON_SYMBOLIC;
    if face.is_italic() {
        flags |= FontFlags::ITALIC;
    }
    if face.is_monospaced() {
        flags |= FontFlags::FIXED_PITCH;
    }
    let asc = face.ascender() as f32 * k;
    let mut d = pdf.font_descriptor(desc);
    d.name(Name(base.as_bytes()))
        .flags(flags)
        .bbox(Rect::new(bb.x_min as f32 * k, bb.y_min as f32 * k, bb.x_max as f32 * k, bb.y_max as f32 * k))
        .italic_angle(face.italic_angle())
        .ascent(asc)
        .descent(face.descender() as f32 * k)
        .cap_height(face.capital_height().map_or(asc * 0.7, |h| h as f32 * k))
        .stem_v(if face.is_bold() { 140.0 } else { 80.0 });
    if cff {
        d.font_file3(file);
    } else {
        d.font_file2(file);
    }
    d.finish();

    let packed = deflate(&sub);
    let mut fs = pdf.stream(file, &packed);
    fs.filter(Filter::FlateDecode);
    if cff {
        fs.pair(Name(b"Subtype"), Name(b"OpenType"));
    } else {
        fs.pair(Name(b"Length1"), sub.len() as i32);
    }
    fs.finish();

    let mut cm = UnicodeCmap::<u16>::new(Name(b"Custom"), SystemInfo { registry: Str(b"Adobe"), ordering: Str(b"UCS"), supplement: 0 });
    for (new, old) in u.remap.remapped_gids().enumerate() {
        if let Some(t) = u.unicode.get(&old) {
            cm.pair_with_multiple(new as u16, t.chars());
        }
    }
    let cm = deflate(&cm.finish());
    pdf.cmap(tounicode, &cm).filter(Filter::FlateDecode);
    Ok(FontRefs { type0 })
}

fn collect_text(rows: &[Row], chars: &mut BTreeSet<char>, styles: &mut [bool; 4]) {
    for r in rows {
        for c in r {
            styles[style_of(c.bold, c.italic)] = true;
            if let Content::Chart(ch) = &c.content {
                for s in &ch.shapes {
                    if let Shape::Text { bold, text, .. } = s {
                        chars.extend(text.chars());
                        styles[style_of(*bold, false)] = true;
                    }
                }
            }
            if let Content::Text(ps) = &c.content {
                for p in ps {
                    if let Piece::Lit(s) = p {
                        chars.extend(s.chars());
                    }
                }
                if c.has_page_number() {
                    chars.extend('0'..='9');
                }
            }
        }
    }
}

/// The report as a PDF.
pub fn render(doc: &Doc, o: &PdfOpts) -> Result<PdfOut, String> {
    let (pw, ph) = page_points(&doc.page);
    let margin = doc.page.margin as f32 * 72.0 / 25.4;
    if margin * 2.0 + 36.0 >= pw.min(ph) {
        return Err(format!("the margin of {} mm leaves no room on a {} page", doc.page.margin, doc.page.size));
    }
    let cw = pw - 2.0 * margin;

    // the characters and styles the document uses
    let mut chars: BTreeSet<char> = BTreeSet::new();
    let mut styles = [true, false, false, false];
    collect_text(&doc.page_header, &mut chars, &mut styles);
    collect_text(&doc.page_footer, &mut chars, &mut styles);
    for b in &doc.body {
        collect_text(&b.rows, &mut chars, &mut styles);
    }
    chars.insert(' ');

    let mut lib = Library::new(&o.font_dirs);
    let mut chains: [Vec<usize>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for s in 0..4 {
        if styles[s] {
            chains[s] = lib.chain(&o.family, s, &chars)?;
        }
    }
    for s in 1..4 {
        if chains[s].is_empty() {
            chains[s] = chains[0].clone();
        }
    }
    let lib = lib;
    let datas: Vec<&[u8]> = lib.files.iter().map(|f| f.data.as_slice()).collect();
    let mut sh = Shaper::new(&datas, chains);

    // header and footer heights (measured with the widest page numbers), then the body in rows
    let head_m: Vec<RowL> = doc.page_header.iter().map(|r| layout_row(&mut sh, r, MEASURE_PAGES, MEASURE_PAGES, cw)).collect();
    let foot_m: Vec<RowL> = doc.page_footer.iter().map(|r| layout_row(&mut sh, r, MEASURE_PAGES, MEASURE_PAGES, cw)).collect();
    let hh = rows_height(&head_m);
    let fh = rows_height(&foot_m);
    drop(head_m);
    drop(foot_m);
    let area = ph - 2.0 * margin - hh - fh - if hh > 0.0 { BAND_GAP } else { 0.0 } - if fh > 0.0 { BAND_GAP } else { 0.0 };
    if area < 20.0 {
        return Err("the page header and footer leave no room for the body".to_string());
    }
    let mut items: Vec<Item> = Vec::new();
    for b in &doc.body {
        let header_kind = matches!(b.kind, BlockKind::ReportHeader | BlockKind::GroupHeader | BlockKind::NestedHeader);
        if b.rows.is_empty() && b.new_page {
            items.push(Item { row: RowL { height: 0.0, parts: Vec::new() }, np: true, keep_next: false });
        }
        for (i, r) in b.rows.iter().enumerate() {
            items.push(Item { row: layout_row(&mut sh, r, 1, 1, cw), np: b.new_page && i == 0, keep_next: header_kind && i + 1 == b.rows.len() });
        }
    }

    // pages: the indexes of the items of each and their offsets from the top of the body area
    let mut pages: Vec<Vec<(usize, f32)>> = vec![Vec::new()];
    let mut y = 0.0f32;
    for i in 0..items.len() {
        let it = &items[i];
        let next_h = if it.keep_next && i + 1 < items.len() && !items[i + 1].np { items[i + 1].row.height } else { 0.0 };
        let has = pages.last().is_some_and(|p| !p.is_empty());
        if has && (it.np || y + it.row.height + next_h > area) {
            pages.push(Vec::new());
            y = 0.0;
        }
        if let Some(p) = pages.last_mut() {
            p.push((i, y));
        }
        y += it.row.height;
    }
    let total = pages.len();

    // every page's operations, with the real page numbers in the header and footer
    let mut placer = Placer { uses: BTreeMap::new() };
    let mut page_ops: Vec<(Vec<Op>, BTreeSet<usize>)> = Vec::new();
    for (pi, p) in pages.iter().enumerate() {
        let mut ops = Vec::new();
        let mut fonts = BTreeSet::new();
        let mut top = ph - margin;
        for r in &doc.page_header {
            let l = layout_row(&mut sh, r, pi + 1, total, cw);
            placer.place(&l, margin, top, &mut ops, &mut fonts);
            top -= l.height;
        }
        let body_top = ph - margin - hh - if hh > 0.0 { BAND_GAP } else { 0.0 };
        for (i, oy) in p {
            placer.place(&items[*i].row, margin, body_top - oy, &mut ops, &mut fonts);
        }
        let mut ftop = margin + fh;
        for r in &doc.page_footer {
            let l = layout_row(&mut sh, r, pi + 1, total, cw);
            placer.place(&l, margin, ftop, &mut ops, &mut fonts);
            ftop -= l.height;
        }
        page_ops.push((ops, fonts));
    }

    // the file
    let mut pdf = Pdf::new();
    let (cat, tree, info) = (Ref::new(1), Ref::new(2), Ref::new(3));
    let mut next = 4;
    let mut font_refs: BTreeMap<usize, FontRefs> = BTreeMap::new();
    for (idx, u) in &placer.uses {
        font_refs.insert(*idx, write_font(&mut pdf, &mut next, &lib, &sh, *idx, u)?);
    }
    let mut page_ids = Vec::new();
    for (ops, fonts) in &page_ops {
        let (pid, cid) = (Ref::new(next), Ref::new(next + 1));
        next += 2;
        let mut c = Stream::new();
        c.set_line_width(0.5);
        for op in ops {
            match op {
                Op::Text { font, size, x, y, glyphs } => emit_text(&mut c, &sh, &placer, *font, *size, *x, *y, glyphs),
                Op::Line { x1, y1, x2, y2 } => {
                    c.move_to(*x1, *y1).line_to(*x2, *y2).stroke();
                }
                Op::Rect { x, y, w, h } => {
                    c.rect(*x, *y, *w, *h).stroke();
                }
                Op::Poly { pts, closed, fill, stroke } => {
                    let unit = |v: u8| v as f32 / 255.0;
                    c.save_state();
                    if let Some((r, g, b)) = fill {
                        c.set_fill_rgb(unit(*r), unit(*g), unit(*b));
                    }
                    if let Some(((r, g, b), w)) = stroke {
                        c.set_stroke_rgb(unit(*r), unit(*g), unit(*b));
                        c.set_line_width(*w);
                    }
                    for (i, (px, py)) in pts.iter().enumerate() {
                        if i == 0 {
                            c.move_to(*px, *py);
                        } else {
                            c.line_to(*px, *py);
                        }
                    }
                    if *closed {
                        c.close_path();
                    }
                    match (fill.is_some(), stroke.is_some()) {
                        (true, true) => c.fill_nonzero_and_stroke(),
                        (true, false) => c.fill_nonzero(),
                        (false, true) => c.stroke(),
                        (false, false) => c.end_path(),
                    };
                    c.restore_state();
                }
            }
        }
        let data = deflate(&c.finish());
        pdf.stream(cid, &data).filter(Filter::FlateDecode);
        let mut page = pdf.page(pid);
        page.parent(tree).media_box(Rect::new(0.0, 0.0, pw, ph)).contents(cid);
        {
            let mut res = page.resources();
            let mut fd = res.fonts();
            for f in fonts {
                let name = format!("F{}", f);
                fd.pair(Name(name.as_bytes()), font_refs[f].type0);
            }
        }
        page.finish();
        page_ids.push(pid);
    }
    pdf.catalog(cat).pages(tree);
    pdf.pages(tree).kids(page_ids.iter().copied()).count(page_ids.len() as i32);
    let mut di = pdf.document_info(info);
    if !doc.title.is_empty() {
        di.title(TextStr(&doc.title));
    }
    di.creator(TextStr("WebMV report writer")).producer(TextStr("WebMV report writer"));
    di.finish();
    let bytes = pdf.finish();
    Ok(PdfOut { bytes, pages: total, notes: lib.notes.clone() })
}
