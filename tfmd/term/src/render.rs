// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The renderer: drawing by difference.
//!
//! The renderer keeps a *shadow* of what the terminal shows and, given the [`Buffer`] the
//! program wants, writes the fewest standard ANSI / VT bytes that make the terminal match.
//! It is the only module that writes escape sequences.  It does no I/O: it appends bytes to a
//! `Vec<u8>` the caller sends.
//!
//! The algorithm, per row, left to right:
//! 1. a cell is *changed* when its text, width or look differs from the shadow (two styles that
//!    resolve to the same look are the same; a blank cell ignores what it cannot show);
//! 2. a run starts at the first changed cell; the cursor is moved there by the shortest of
//!    absolute (`CUP`), column (`CHA`), relative (`CUF`/`CUB`/`CUU`/`CUD`), `CR` and `BS` forms;
//! 3. cells are written with the fewest SGR parameters (an incremental change, or a reset and
//!    a full set, whichever is shorter);
//! 4. after each cell, if the next changed cell is a few columns on, the unchanged cells between
//!    are written through when that costs no more bytes than a cursor move;
//! 5. a changed tail of identical blank cells is erased with `EL` (`ESC [ K`) when that is shorter.
//!
//! The setup assumes auto-wrap off ([`Renderer::enter`] sends it), so writing the last column
//! never scrolls; the cursor position is then unknown and the next move is absolute.

use crate::buffer::{Buffer, Cell};
use crate::style::{attr, Color, ColorLevel, Resolved, Theme};

/// What the terminal can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    /// Colour level the theme is resolved at.
    pub color: ColorLevel,
    /// Use `ESC [ K` to blank the rest of a line (needs a terminal that erases with the current
    /// background, as xterm-family terminals do).
    pub erase_line: bool,
    /// Wrap each frame in synchronized-update markers (`?2026`), 32 bytes a frame.
    pub sync: bool,
}

impl Default for Caps {
    fn default() -> Caps {
        Caps { color: ColorLevel::Ansi256, erase_line: true, sync: false }
    }
}

/// What the terminal mode setup turns on ([`Renderer::enter`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    /// Use the alternate screen.
    pub alt_screen: bool,
    /// Report the mouse (SGR 1006 form, with drags).
    pub mouse: bool,
    /// Bracketed paste.
    pub bracketed_paste: bool,
}

impl Default for Setup {
    fn default() -> Setup {
        Setup { alt_screen: true, mouse: true, bracketed_paste: true }
    }
}

/// What one render did: the bandwidth counter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// Bytes appended to the output.
    pub bytes: usize,
    /// Cells written (a wide character is one).
    pub cells: usize,
    /// Cursor moves emitted.
    pub moves: usize,
    /// True when the whole screen was cleared and redrawn.
    pub full: bool,
}

/// Draws a [`Buffer`] onto a terminal by difference.
pub struct Renderer {
    caps: Caps,
    theme: Theme,
    w: usize,
    h: usize,
    shadow: Vec<Cell>,
    cursor: Option<(usize, usize)>,
    pen: Resolved,
    cursor_visible: Option<bool>,
    force_full: bool,
    frames: u64,
    total_bytes: u64,
}

fn colour_params(p: &mut Vec<String>, c: Color, fg: bool) {
    let (base, ext, def) = if fg { (30, 38, 39) } else { (40, 48, 49) };
    match c {
        Color::Default => p.push(def.to_string()),
        Color::Ansi8(n) => p.push((base + n as u32).to_string()),
        Color::Ansi256(n) => p.push(format!("{ext};5;{n}")),
        Color::Rgb(r, g, b) => p.push(format!("{ext};2;{r};{g};{b}")),
    }
}

/// The bytes that change the terminal's pen from `from` to `to`.
fn sgr(from: Resolved, to: Resolved) -> Vec<u8> {
    if from == to {
        return Vec::new();
    }
    if to == Resolved::DEFAULT {
        return b"\x1b[m".to_vec();
    }
    const ON: [(u8, &str); 5] = [(attr::BOLD, "1"), (attr::DIM, "2"), (attr::ITALIC, "3"), (attr::UNDERLINE, "4"), (attr::REVERSE, "7")];
    let flags_on = |p: &mut Vec<String>, have: u8| {
        for (f, code) in ON {
            if to.flags & f != 0 && have & f == 0 {
                p.push(code.to_string());
            }
        }
    };
    // From a reset: flags, then the colours that are not the default.
    let mut full: Vec<String> = Vec::new();
    flags_on(&mut full, 0);
    if to.fg != Color::Default {
        colour_params(&mut full, to.fg, true);
    }
    if to.bg != Color::Default {
        colour_params(&mut full, to.bg, false);
    }
    let from_reset = if from == Resolved::DEFAULT {
        format!("\x1b[{}m", full.join(";"))
    } else {
        format!("\x1b[0;{}m", full.join(";"))
    };
    // Incrementally.
    let mut inc: Vec<String> = Vec::new();
    let mut cur = from.flags;
    for (mask, code) in [
        (attr::BOLD | attr::DIM, "22"),
        (attr::ITALIC, "23"),
        (attr::UNDERLINE, "24"),
        (attr::REVERSE, "27"),
    ] {
        if cur & mask & !to.flags != 0 {
            inc.push(code.to_string());
            cur &= !mask;
        }
    }
    flags_on(&mut inc, cur);
    if to.fg != from.fg {
        colour_params(&mut inc, to.fg, true);
    }
    if to.bg != from.bg {
        colour_params(&mut inc, to.bg, false);
    }
    let incremental = format!("\x1b[{}m", inc.join(";"));
    let best = if incremental.len() <= from_reset.len() { incremental } else { from_reset };
    best.into_bytes()
}

/// The cheapest bytes that move the cursor from `from` (if known) to column `x`, row `y`.
fn move_bytes(from: Option<(usize, usize)>, x: usize, y: usize) -> Vec<u8> {
    let mut best: Vec<u8> = Vec::new();
    let cup = if x == 0 && y == 0 {
        b"\x1b[H".to_vec()
    } else if x == 0 {
        format!("\x1b[{}H", y + 1).into_bytes()
    } else {
        format!("\x1b[{};{}H", y + 1, x + 1).into_bytes()
    };
    best.extend_from_slice(&cup);
    let Some((cx, cy)) = from else { return best };
    let mut consider = |c: Vec<u8>| {
        if c.len() < best.len() {
            best = c;
        }
    };
    let step = |n: usize, f: char| -> Vec<u8> {
        if n == 1 {
            format!("\x1b[{f}").into_bytes()
        } else {
            format!("\x1b[{n}{f}").into_bytes()
        }
    };
    if y == cy {
        if x > cx {
            consider(step(x - cx, 'C'));
        } else if x < cx {
            consider(if cx - x == 1 { b"\x08".to_vec() } else { step(cx - x, 'D') });
        }
        consider(if x == 0 { b"\r".to_vec() } else { format!("\x1b[{}G", x + 1).into_bytes() });
    } else if x == cx {
        consider(if y > cy { step(y - cy, 'B') } else { step(cy - y, 'A') });
    } else if x == 0 && y > cy {
        let mut v = b"\r".to_vec();
        v.extend(step(y - cy, 'B'));
        consider(v);
    }
    best
}

impl Renderer {
    /// A renderer that knows nothing of the terminal: the first render is a full draw.
    pub fn new(caps: Caps) -> Renderer {
        Renderer {
            caps,
            theme: Theme::standard(),
            w: 0,
            h: 0,
            shadow: Vec::new(),
            cursor: None,
            pen: Resolved::DEFAULT,
            cursor_visible: None,
            force_full: true,
            frames: 0,
            total_bytes: 0,
        }
    }

    /// Use another theme.  The next render is a full draw (the terminal may show old looks).
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        self.force_full = true;
    }

    /// The theme in force.
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Change the capabilities.  The next render is a full draw.
    pub fn set_caps(&mut self, caps: Caps) {
        self.caps = caps;
        self.force_full = true;
    }

    /// The capabilities in force.
    pub fn caps(&self) -> Caps {
        self.caps
    }

    /// Make the next render a full clear and redraw (after a resize, or when the terminal may
    /// have been disturbed).  A buffer of a new size does this by itself.
    pub fn request_full(&mut self) {
        self.force_full = true;
    }

    /// Frames rendered so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Bytes emitted by [`Renderer::render`] so far (setup and restore bytes not counted).
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    /// Terminal setup bytes; also makes the next render a full draw.
    pub fn enter(&mut self, s: &Setup, out: &mut Vec<u8>) {
        if s.alt_screen {
            out.extend_from_slice(b"\x1b[?1049h");
        }
        out.extend_from_slice(b"\x1b[?7l\x1b[?25l");
        if s.bracketed_paste {
            out.extend_from_slice(b"\x1b[?2004h");
        }
        if s.mouse {
            out.extend_from_slice(b"\x1b[?1000h\x1b[?1002h\x1b[?1006h");
        }
        self.force_full = true;
        self.cursor_visible = Some(false);
        self.pen = Resolved::DEFAULT;
    }

    /// The bytes that put the terminal back as [`Renderer::enter`] found it.
    pub fn leave(&mut self, s: &Setup, out: &mut Vec<u8>) {
        if s.mouse {
            out.extend_from_slice(b"\x1b[?1006l\x1b[?1002l\x1b[?1000l");
        }
        if s.bracketed_paste {
            out.extend_from_slice(b"\x1b[?2004l");
        }
        out.extend_from_slice(b"\x1b[m\x1b[?25h\x1b[?7h");
        if s.alt_screen {
            out.extend_from_slice(b"\x1b[?1049l");
        }
        self.force_full = true;
        self.cursor_visible = None;
        self.pen = Resolved::DEFAULT;
    }

    fn resolve(&self, c: &Cell) -> Resolved {
        self.theme.resolve(c.style(), self.caps.color)
    }

    fn same(&self, a: &Cell, b: &Cell) -> bool {
        if a.text() != b.text() || a.width() != b.width() {
            return false;
        }
        if a.style() == b.style() || a.is_continuation() {
            return true;
        }
        let (ra, rb) = (self.resolve(a), self.resolve(b));
        if a.is_blank() {
            ra.visible_on_blank() == rb.visible_on_blank()
        } else {
            ra == rb
        }
    }

    /// The look `c` must be written in when the pen is `pen`, or `None` if the pen will do.
    fn want(&self, pen: Resolved, c: &Cell) -> Option<Resolved> {
        let to = self.resolve(c);
        if to == pen || (c.is_blank() && to.visible_on_blank() == pen.visible_on_blank()) {
            None
        } else {
            Some(to)
        }
    }

    fn set_pen(&mut self, c: &Cell, out: &mut Vec<u8>) {
        if let Some(to) = self.want(self.pen, c) {
            out.extend_from_slice(&sgr(self.pen, to));
            self.pen = to;
        }
    }

    fn move_to(&mut self, x: usize, y: usize, out: &mut Vec<u8>, fr: &mut Frame) {
        if self.cursor == Some((x, y)) {
            return;
        }
        out.extend_from_slice(&move_bytes(self.cursor, x, y));
        self.cursor = Some((x, y));
        fr.moves += 1;
    }

    /// Bytes to write cells `from..to` of a row starting from the current pen.
    fn gap_cost(&self, row: &[Cell], from: usize, to: usize) -> usize {
        let mut pen = self.pen;
        let mut n = 0;
        for c in &row[from..to] {
            if c.is_continuation() {
                continue;
            }
            if let Some(t) = self.want(pen, c) {
                n += sgr(pen, t).len();
                pen = t;
            }
            n += c.text().len();
        }
        n
    }

    /// Append to `out` the bytes that make the terminal show `buf`; returns what it cost.
    pub fn render(&mut self, buf: &Buffer, out: &mut Vec<u8>) -> Frame {
        let start = out.len();
        let mut fr = Frame::default();
        if self.force_full || buf.width() != self.w || buf.height() != self.h {
            self.force_full = false;
            fr.full = true;
            out.extend_from_slice(b"\x1b[m\x1b[H\x1b[2J");
            self.pen = Resolved::DEFAULT;
            self.cursor = Some((0, 0));
            self.w = buf.width();
            self.h = buf.height();
            let blank = Cell::blank(crate::style::Style::NORMAL);
            let cleared = self.theme.resolve(blank.style(), self.caps.color).visible_on_blank()
                == Resolved::DEFAULT.visible_on_blank();
            self.shadow = vec![if cleared { blank } else { Cell::unknown() }; self.w * self.h];
        }
        for y in 0..self.h {
            self.row(y, buf, out, &mut fr);
        }
        self.finish_cursor(buf, out, &mut fr);
        if self.caps.sync && out.len() > start {
            out.splice(start..start, b"\x1b[?2026h".iter().copied());
            out.extend_from_slice(b"\x1b[?2026l");
        }
        fr.bytes = out.len() - start;
        self.frames += 1;
        self.total_bytes += fr.bytes as u64;
        fr
    }

    fn finish_cursor(&mut self, buf: &Buffer, out: &mut Vec<u8>, fr: &mut Frame) {
        match buf.cursor() {
            Some((x, y)) if x < self.w && y < self.h => {
                self.move_to(x, y, out, fr);
                if self.cursor_visible != Some(true) {
                    out.extend_from_slice(b"\x1b[?25h");
                    self.cursor_visible = Some(true);
                }
            }
            _ => {
                if self.cursor_visible != Some(false) {
                    out.extend_from_slice(b"\x1b[?25l");
                    self.cursor_visible = Some(false);
                }
            }
        }
    }

    fn row(&mut self, y: usize, buf: &Buffer, out: &mut Vec<u8>, fr: &mut Frame) {
        let w = self.w;
        let base = y * w;
        if w == 0 {
            return;
        }
        let cells = &buf.cells()[base..base + w];
        // Where the row's tail of identical, erasable blanks starts (w: none).
        let mut tail = w;
        if self.caps.erase_line && cells[w - 1].is_blank() {
            let look = self.resolve(&cells[w - 1]);
            if look.flags & (attr::REVERSE | attr::UNDERLINE) == 0 {
                tail = w - 1;
                while tail > 0 && cells[tail - 1] == cells[w - 1] {
                    tail -= 1;
                }
            }
        }
        let changed = |this: &Renderer, i: usize| !this.same(&this.shadow[base + i], &cells[i]);
        let mut x = 0;
        while x < w {
            if !changed(self, x) {
                x += 1;
                continue;
            }
            let mut cx = x;
            if cells[cx].is_continuation() && cx > 0 {
                cx -= 1;
            }
            self.move_to(cx, y, out, fr);
            loop {
                if cx >= tail && w - cx >= 4 && (cx..w).any(|i| changed(self, i)) {
                    self.set_pen(&cells[cx], out);
                    out.extend_from_slice(b"\x1b[K");
                    for i in cx..w {
                        self.shadow[base + i] = cells[i].clone();
                    }
                    fr.cells += w - cx;
                    cx = w;
                    break;
                }
                let c = &cells[cx];
                if c.is_continuation() {
                    cx += 1;
                } else {
                    self.set_pen(c, out);
                    out.extend_from_slice(c.text().as_bytes());
                    self.shadow[base + cx] = c.clone();
                    if c.width() == 2 {
                        self.shadow[base + cx + 1] = cells[cx + 1].clone();
                    }
                    fr.cells += 1;
                    cx += c.width();
                }
                self.cursor = if cx >= w { None } else { Some((cx, y)) };
                if cx >= w {
                    break;
                }
                let Some(mut n) = (cx..w).find(|&i| changed(self, i)) else { break };
                if cells[n].is_continuation() && n > cx {
                    n -= 1;
                }
                let gap = n - cx;
                if gap > 0 {
                    if gap > 10 {
                        break;
                    }
                    let mv = move_bytes(self.cursor, n, y).len();
                    if self.gap_cost(cells, cx, n) > mv {
                        break;
                    }
                }
            }
            x = cx.max(x + 1).min(w);
        }
    }
}

/// Every escape sequence a screen needs, for a program that wants a plain full redraw to
/// compare bytes with: clear, then every non-blank cell with an absolute move.  Used by the
/// bandwidth tests as the "naive" baseline.
pub fn naive_full_redraw(buf: &Buffer, theme: &Theme, color: ColorLevel) -> Vec<u8> {
    let mut out = b"\x1b[m\x1b[2J".to_vec();
    for y in 0..buf.height() {
        out.extend_from_slice(format!("\x1b[{};1H", y + 1).as_bytes());
        let mut pen = Resolved::DEFAULT;
        for x in 0..buf.width() {
            let c = buf.cell(x, y).expect("in range");
            if c.is_continuation() {
                continue;
            }
            let to = theme.resolve(c.style(), color);
            out.extend_from_slice(&sgr(pen, to));
            pen = to;
            out.extend_from_slice(c.text().as_bytes());
        }
    }
    out
}
