// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A small terminal emulator for the tests: it reads the bytes the renderer emits and keeps the
//! grid a real terminal would show (auto-wrap off, erase with the current background).  A test
//! compares that grid with the buffer: if the diff were wrong, they would differ.

#![allow(dead_code)]

use term::style::{attr, Color, ColorLevel, Resolved, Theme};
use term::Buffer;
use text::grapheme::graphemes;
use text::width::cluster_width;

#[derive(Clone, Debug, PartialEq)]
pub struct Ec {
    pub text: String,
    pub width: u8,
    pub look: Resolved,
}

fn blank(look: Resolved) -> Ec {
    Ec { text: " ".into(), width: 1, look }
}

pub struct Emu {
    pub w: usize,
    pub h: usize,
    pub grid: Vec<Ec>,
    pub x: usize,
    pub y: usize,
    pub pen: Resolved,
}

impl Emu {
    /// A terminal showing garbage, so a missing clear or write is seen.
    pub fn new(w: usize, h: usize) -> Emu {
        let junk = Ec {
            text: "?".into(),
            width: 1,
            look: Resolved { fg: Color::Ansi8(1), bg: Color::Ansi8(2), flags: attr::BOLD },
        };
        Emu { w, h, grid: vec![junk; w * h], x: 0, y: 0, pen: Resolved::DEFAULT }
    }

    fn unpair(&mut self, x: usize, y: usize) {
        let i = y * self.w + x;
        if self.grid[i].width == 0 && x > 0 {
            let look = self.grid[i - 1].look;
            self.grid[i - 1] = blank(look);
        } else if self.grid[i].width == 2 && x + 1 < self.w {
            let look = self.grid[i + 1].look;
            self.grid[i + 1] = blank(look);
        }
    }

    fn put(&mut self, g: &str) {
        let w = cluster_width(g).clamp(1, 2);
        if self.y >= self.h {
            return;
        }
        if self.x + w > self.w {
            // No room (auto-wrap off): the real terminal overwrites the last column.
            self.x = self.w - 1;
            if w == 2 {
                return;
            }
        }
        let (x, y) = (self.x, self.y);
        self.unpair(x, y);
        let i = y * self.w + x;
        if w == 2 {
            self.unpair(x + 1, y);
            self.grid[i] = Ec { text: g.into(), width: 2, look: self.pen };
            self.grid[i + 1] = Ec { text: String::new(), width: 0, look: self.pen };
        } else {
            self.grid[i] = Ec { text: g.into(), width: 1, look: self.pen };
        }
        self.x = (self.x + w).min(self.w - 1);
    }

    fn sgr(&mut self, params: &[u32], raw: &str) {
        let _ = raw;
        let mut i = 0;
        if params.is_empty() {
            self.pen = Resolved::DEFAULT;
            return;
        }
        while i < params.len() {
            let p = params[i];
            match p {
                0 => self.pen = Resolved::DEFAULT,
                1 => self.pen.flags |= attr::BOLD,
                2 => self.pen.flags |= attr::DIM,
                3 => self.pen.flags |= attr::ITALIC,
                4 => self.pen.flags |= attr::UNDERLINE,
                7 => self.pen.flags |= attr::REVERSE,
                22 => self.pen.flags &= !(attr::BOLD | attr::DIM),
                23 => self.pen.flags &= !attr::ITALIC,
                24 => self.pen.flags &= !attr::UNDERLINE,
                27 => self.pen.flags &= !attr::REVERSE,
                30..=37 => self.pen.fg = Color::Ansi8((p - 30) as u8),
                40..=47 => self.pen.bg = Color::Ansi8((p - 40) as u8),
                39 => self.pen.fg = Color::Default,
                49 => self.pen.bg = Color::Default,
                38 | 48 => {
                    let c = if params.get(i + 1) == Some(&5) {
                        let c = Color::Ansi256(params[i + 2] as u8);
                        i += 2;
                        c
                    } else {
                        assert_eq!(params.get(i + 1), Some(&2), "bad extended colour");
                        let c = Color::Rgb(params[i + 2] as u8, params[i + 3] as u8, params[i + 4] as u8);
                        i += 4;
                        c
                    };
                    if p == 38 {
                        self.pen.fg = c
                    } else {
                        self.pen.bg = c
                    }
                }
                other => panic!("emulator: unknown SGR {other}"),
            }
            i += 1;
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            match b {
                0x1B => {
                    assert_eq!(bytes.get(i + 1), Some(&b'['), "only CSI is emitted");
                    let mut j = i + 2;
                    while !(0x40..=0x7E).contains(&bytes[j]) {
                        j += 1;
                    }
                    let f = bytes[j];
                    let ptxt = std::str::from_utf8(&bytes[i + 2..j]).unwrap().to_string();
                    i = j + 1;
                    if let Some(rest) = ptxt.strip_prefix('?') {
                        let _ = rest;
                        continue; // mode set / reset: not modelled
                    }
                    let p: Vec<u32> = if ptxt.is_empty() {
                        vec![]
                    } else {
                        ptxt.split(';').map(|s| if s.is_empty() { 0 } else { s.parse().unwrap() }).collect()
                    };
                    let n = |k: usize, d: u32| -> usize { p.get(k).copied().filter(|&v| v != 0).unwrap_or(d) as usize };
                    match f {
                        b'H' => {
                            self.y = (n(0, 1) - 1).min(self.h - 1);
                            self.x = (n(1, 1) - 1).min(self.w - 1);
                        }
                        b'A' => self.y = self.y.saturating_sub(n(0, 1)),
                        b'B' => self.y = (self.y + n(0, 1)).min(self.h - 1),
                        b'C' => self.x = (self.x + n(0, 1)).min(self.w - 1),
                        b'D' => self.x = self.x.saturating_sub(n(0, 1)),
                        b'G' => self.x = (n(0, 1) - 1).min(self.w - 1),
                        b'K' => {
                            assert!(p.is_empty() || p == [0]);
                            let look = Resolved { fg: Color::Default, bg: self.pen.bg, flags: 0 };
                            for x in self.x..self.w {
                                let k = self.y * self.w + x;
                                self.grid[k] = blank(look);
                            }
                        }
                        b'J' => {
                            assert_eq!(p, [2]);
                            let look = Resolved { fg: Color::Default, bg: self.pen.bg, flags: 0 };
                            for c in self.grid.iter_mut() {
                                *c = blank(look);
                            }
                        }
                        b'm' => self.sgr(&p, &ptxt),
                        other => panic!("emulator: unexpected CSI final {:?}", other as char),
                    }
                }
                b'\r' => {
                    self.x = 0;
                    i += 1;
                }
                0x08 => {
                    self.x = self.x.saturating_sub(1);
                    i += 1;
                }
                b if b < 0x20 || b == 0x7F => panic!("emulator: control byte {b:#x} reached the terminal"),
                _ => {
                    let mut j = i;
                    while j < bytes.len() && bytes[j] != 0x1B && bytes[j] >= 0x20 && bytes[j] != 0x7F {
                        j += 1;
                    }
                    let s = std::str::from_utf8(&bytes[i..j]).expect("emitted text is UTF-8");
                    for g in graphemes(s) {
                        self.put(g);
                    }
                    i = j;
                }
            }
        }
    }

    /// The text of a row.
    pub fn row_text(&self, y: usize) -> String {
        self.grid[y * self.w..(y + 1) * self.w].iter().map(|c| c.text.as_str()).collect()
    }
}

/// Compare what the emulated terminal shows with the buffer, at a colour level; `Err` says
/// where they differ.
pub fn same(emu: &Emu, buf: &Buffer, theme: &Theme, level: ColorLevel, ctx: &str) -> Result<(), String> {
    assert_eq!((emu.w, emu.h), (buf.width(), buf.height()));
    for y in 0..buf.height() {
        for x in 0..buf.width() {
            let c = buf.cell(x, y).unwrap();
            let e = &emu.grid[y * emu.w + x];
            if e.text != c.text() || e.width as usize != c.width() {
                return Err(format!(
                    "{ctx}: cell ({x},{y}) terminal {:?} width {}, buffer {:?} width {}\nterm: {:?}\nbuf:  {:?}",
                    e.text,
                    e.width,
                    c.text(),
                    c.width(),
                    emu.row_text(y),
                    buf.row_text(y)
                ));
            }
            if c.is_continuation() {
                continue;
            }
            let want = theme.resolve(c.style(), level);
            let ok = if c.is_blank() { e.look.visible_on_blank() == want.visible_on_blank() } else { e.look == want };
            if !ok {
                return Err(format!("{ctx}: look at ({x},{y}): terminal {:?}, buffer {:?} ({:?})", e.look, want, c.style()));
            }
        }
    }
    Ok(())
}

/// [`same`], panicking on a difference.
pub fn assert_same(emu: &Emu, buf: &Buffer, theme: &Theme, level: ColorLevel, ctx: &str) {
    if let Err(m) = same(emu, buf, theme, level, ctx) {
        panic!("{m}");
    }
}
