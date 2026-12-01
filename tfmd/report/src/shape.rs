// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Text to glyphs for the PDF writer: face choice, a small bidirectional reordering, and shaping with rustybuzz.
//!
//! A line of text is cut into RUNS of one face and one direction level, the runs are put in visual order, and each
//! run is shaped on its own (ligatures, accents, Arabic joining, Indic reordering, kerning are rustybuzz's).
//!
//! What the bidirectional step supports (a simplified UAX #9, written from the algorithm's description):
//! * the paragraph direction is the first strong letter's (left-to-right when there is none);
//! * letters of Hebrew, Arabic, Syriac, Thaana, N'Ko and the other right-to-left scripts run right to left, others left
//!   to right; digits that follow a right-to-left letter stay left to right inside it; Arabic-Indic digits too;
//! * punctuation and spaces between two letters of one direction take that direction, otherwise the paragraph's;
//!   a combining mark follows the character before it;
//! * the runs are reordered by rule L2 (reverse from the highest level down to the lowest odd one); a bracket in a
//!   right-to-left run is mirrored by the shaper.
//! Not supported: explicit embeddings, overrides and isolates (U+202A-U+2069 are shown as nothing), the bracket-pair
//! rule N0, and a paragraph whose lines are justified.

use crate::fonts::style_of;
use rustybuzz::{Direction, Face, UnicodeBuffer};
use std::collections::HashMap;

/// One shaped glyph, in thousandths of an em.
#[derive(Debug, Clone, PartialEq)]
pub struct G {
    /// The index of the font in the library.
    pub font: usize,
    pub gid: u16,
    pub adv: f32,
    pub xo: f32,
    pub yo: f32,
    /// The text this glyph stands for (empty for the second glyph of one cluster).
    pub text: String,
}

/// A line shaped: its glyphs in visual order, and its width in thousandths of an em.
#[derive(Debug, Clone, Default)]
pub struct Shaped {
    pub glyphs: Vec<G>,
    pub width: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cls {
    L,
    R,
    /// A European digit.
    En,
    /// An Arabic-Indic digit.
    An,
    Neutral,
}

fn is_rtl_char(c: char) -> bool {
    let u = c as u32;
    matches!(u,
        0x0590..=0x05FF | 0x0600..=0x07BF | 0x07C0..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF | 0x200F)
        && !is_an_digit(c)
}

fn is_an_digit(c: char) -> bool {
    matches!(c as u32, 0x0660..=0x0669 | 0x066B | 0x066C)
}

fn is_ignorable(c: char) -> bool {
    matches!(c as u32, 0x202A..=0x202E | 0x2066..=0x2069)
}

fn is_mark(c: char) -> bool {
    text::width::char_width(c) == 0 && !c.is_control() && !is_ignorable(c)
}

fn classify(c: char) -> Cls {
    if c.is_ascii_digit() || matches!(c as u32, 0x06F0..=0x06F9) {
        Cls::En
    } else if is_an_digit(c) {
        Cls::An
    } else if is_rtl_char(c) {
        Cls::R
    } else if c.is_alphabetic() || (c as u32) >= 0x2E80 && !c.is_whitespace() && !c.is_ascii_punctuation() {
        Cls::L
    } else {
        Cls::Neutral
    }
}

/// Whether a text's paragraph runs right to left: its first strong letter is a right-to-left one.
pub fn paragraph_rtl(s: &str) -> bool {
    for c in s.chars() {
        match classify(c) {
            Cls::R => return true,
            Cls::L => return false,
            _ => {}
        }
    }
    false
}

/// Embedding levels of the characters (see the module comment).
fn levels(chars: &[char], para: u8) -> Vec<u8> {
    let n = chars.len();
    let lvl_l = if para == 0 { 0 } else { 2 };
    // 0 = left-to-right, 1 = right-to-left, for the neutral rule; -1 = neutral
    let mut dir: Vec<i8> = vec![-1; n];
    let mut lv: Vec<u8> = vec![para; n];
    let mut last_strong: i8 = para as i8;
    let mut cls: Vec<Cls> = Vec::with_capacity(n);
    for (i, &c) in chars.iter().enumerate() {
        let k = if i > 0 && is_mark(c) { cls[i - 1] } else { classify(c) };
        cls.push(k);
        match k {
            Cls::L => {
                dir[i] = 0;
                lv[i] = lvl_l;
                last_strong = 0;
            }
            Cls::R => {
                dir[i] = 1;
                lv[i] = 1;
                last_strong = 1;
            }
            Cls::En => {
                if last_strong == 0 {
                    dir[i] = 0;
                    lv[i] = lvl_l;
                } else {
                    dir[i] = 1;
                    lv[i] = 2;
                }
            }
            Cls::An => {
                dir[i] = 1;
                lv[i] = 2;
            }
            Cls::Neutral => {}
        }
    }
    let mut i = 0;
    while i < n {
        if dir[i] != -1 {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && dir[i] == -1 {
            i += 1;
        }
        let before = if start == 0 { para as i8 } else { dir[start - 1] };
        let after = if i == n { para as i8 } else { dir[i] };
        let d = if before == after { before } else { para as i8 };
        let l = if d == 1 { 1 } else { lvl_l };
        for lv_j in lv.iter_mut().take(i).skip(start) {
            *lv_j = l;
        }
    }
    lv
}

/// The shaping side of the PDF writer: faces, and for each style the chain of faces to choose from.
pub struct Shaper<'a> {
    faces: Vec<Option<Face<'a>>>,
    chains: [Vec<usize>; 4],
    upem: Vec<f32>,
    cache: HashMap<(usize, char), bool>,
}

struct Run {
    text: String,
    level: u8,
    font: usize,
}

impl<'a> Shaper<'a> {
    /// `datas` are the font files of the library (in its order); `chains` the face chain of each style.
    pub fn new(datas: &[&'a [u8]], chains: [Vec<usize>; 4]) -> Shaper<'a> {
        let faces: Vec<Option<Face<'a>>> = datas.iter().map(|d| Face::from_slice(d, 0)).collect();
        let upem = faces.iter().map(|f| f.as_ref().map_or(1000.0, |f| f.units_per_em() as f32)).collect();
        Shaper { faces, chains, upem, cache: HashMap::new() }
    }

    pub fn face(&self, i: usize) -> Option<&Face<'a>> {
        self.faces.get(i).and_then(|f| f.as_ref())
    }

    pub fn chain(&self, style: usize) -> &[usize] {
        &self.chains[style]
    }

    fn has(&mut self, font: usize, c: char) -> bool {
        if let Some(b) = self.cache.get(&(font, c)) {
            return *b;
        }
        let b = self.faces[font].as_ref().is_some_and(|f| f.glyph_index(c).is_some());
        self.cache.insert((font, c), b);
        b
    }

    fn pick_font(&mut self, style: usize, c: char, prev: Option<usize>) -> usize {
        let chain = self.chains[style].clone();
        if let Some(p) = prev {
            // spaces, joiners and combining marks stay with the character before them
            if (c.is_whitespace() || c == '\u{200d}' || c == '\u{200c}' || is_mark(c) || (0xFE00..=0xFE0F).contains(&(c as u32))) && self.has(p, c) {
                return p;
            }
        }
        for &f in &chain {
            if self.has(f, c) {
                return f;
            }
        }
        prev.unwrap_or(chain[0])
    }

    fn runs(&mut self, text: &str, style: usize, para: u8) -> Vec<Run> {
        let mut chars: Vec<char> = Vec::new();
        for c in text.chars() {
            if is_ignorable(c) {
                continue;
            }
            chars.push(if c.is_control() || c == '\u{2028}' || c == '\u{2029}' { ' ' } else { c });
        }
        let lv = levels(&chars, para);
        let mut runs: Vec<Run> = Vec::new();
        let mut prev_font: Option<usize> = None;
        for (i, &c) in chars.iter().enumerate() {
            let f = self.pick_font(style, c, prev_font);
            prev_font = Some(f);
            match runs.last_mut() {
                Some(r) if r.level == lv[i] && r.font == f => r.text.push(c),
                _ => runs.push(Run { text: c.to_string(), level: lv[i], font: f }),
            }
        }
        // L2: reverse the runs from the highest level down to the lowest odd level
        let max = runs.iter().map(|r| r.level).max().unwrap_or(0);
        let min_odd = runs.iter().map(|r| r.level).filter(|l| l % 2 == 1).min();
        if let Some(min_odd) = min_odd {
            let mut l = max;
            while l >= min_odd {
                let mut i = 0;
                while i < runs.len() {
                    if runs[i].level >= l {
                        let s = i;
                        while i < runs.len() && runs[i].level >= l {
                            i += 1;
                        }
                        runs[s..i].reverse();
                    } else {
                        i += 1;
                    }
                }
                if l == 0 {
                    break;
                }
                l -= 1;
            }
        }
        runs
    }

    fn shape_run(&self, r: &Run, out: &mut Shaped) {
        let Some(face) = self.faces[r.font].as_ref() else { return };
        let k = 1000.0 / self.upem[r.font];
        let mut buf = UnicodeBuffer::new();
        buf.push_str(&r.text);
        buf.set_direction(if r.level % 2 == 1 { Direction::RightToLeft } else { Direction::LeftToRight });
        let gb = rustybuzz::shape(face, &[], buf);
        let infos = gb.glyph_infos();
        let poss = gb.glyph_positions();
        let mut starts: Vec<u32> = infos.iter().map(|i| i.cluster).collect();
        starts.sort_unstable();
        starts.dedup();
        let mut seen: Vec<u32> = Vec::new();
        for (info, pos) in infos.iter().zip(poss) {
            let text = if seen.contains(&info.cluster) {
                String::new()
            } else {
                seen.push(info.cluster);
                let from = info.cluster as usize;
                let to = starts.iter().copied().find(|s| *s > info.cluster).map_or(r.text.len(), |s| s as usize);
                r.text.get(from..to).unwrap_or("").to_string()
            };
            let g = G { font: r.font, gid: info.glyph_id as u16, adv: pos.x_advance as f32 * k, xo: pos.x_offset as f32 * k, yo: pos.y_offset as f32 * k, text };
            out.width += g.adv;
            out.glyphs.push(g);
        }
    }

    /// Shapes one line (no line break inside) for the style, in the paragraph direction `para_rtl` (or the text's own).
    pub fn shape(&mut self, text: &str, style: usize, para_rtl: Option<bool>) -> Shaped {
        let para = u8::from(para_rtl.unwrap_or_else(|| paragraph_rtl(text)));
        let runs = self.runs(text, style, para);
        let mut out = Shaped::default();
        for r in &runs {
            self.shape_run(r, &mut out);
        }
        out
    }

    /// The width of a line of text in points.
    pub fn width(&mut self, text: &str, style: usize, size: f32, para_rtl: Option<bool>) -> f32 {
        self.shape(text, style, para_rtl).width * size / 1000.0
    }

    pub fn style(bold: bool, italic: bool) -> usize {
        style_of(bold, italic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_of_mixed_text() {
        let s: Vec<char> = "ab \u{05d0}\u{05d1} 12".chars().collect();
        // left-to-right paragraph: the Hebrew letters and the space between them and the digits that follow are one right-to-left stretch
        let l = levels(&s, 0);
        assert_eq!(l[0], 0);
        assert_eq!(l[3], 1);
        assert_eq!(l[4], 1);
        assert_eq!(l[6], 2);
        let s: Vec<char> = "\u{05d0} ab".chars().collect();
        assert!(paragraph_rtl("\u{05d0} ab"));
        let l = levels(&s, 1);
        assert_eq!(l, vec![1, 1, 2, 2]);
    }

    #[test]
    fn digits_before_any_right_to_left_letter_stay_left() {
        let s: Vec<char> = "12 \u{05d0}".chars().collect();
        assert_eq!(levels(&s, 0), vec![0, 0, 0, 1]);
    }
}
