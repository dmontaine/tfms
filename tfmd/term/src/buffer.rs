// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The cell buffer: what the program wants the screen to show.
//!
//! One cell holds one grapheme cluster (a base with its combining marks, never split) and a
//! [`Style`].  A wide character (East Asian, emoji) takes two cells: the left one holds the text
//! with width 2, the right one is a *continuation* (width 0, no text).  Widths come from
//! `text::width::cluster_width`; there is no table here.
//!
//! Control characters (C0, DEL, C1) are never stored: they are drawn as visible placeholders
//! (U+2400 block for C0 and DEL, U+FFFD for C1), so they cannot reach the terminal.

use crate::style::Style;
use text::grapheme::graphemes;
use text::width::cluster_width;

const INLINE: usize = 15;

/// Cell text: inline for short clusters, on the heap for a long one.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Glyph {
    Inline(u8, [u8; INLINE]),
    Heap(Box<str>),
}

impl Glyph {
    fn new(s: &str) -> Glyph {
        if s.len() <= INLINE {
            let mut b = [0u8; INLINE];
            b[..s.len()].copy_from_slice(s.as_bytes());
            Glyph::Inline(s.len() as u8, b)
        } else {
            Glyph::Heap(s.into())
        }
    }

    fn as_str(&self) -> &str {
        match self {
            Glyph::Inline(n, b) => std::str::from_utf8(&b[..*n as usize]).unwrap_or(""),
            Glyph::Heap(s) => s,
        }
    }

    fn push_str(&mut self, more: &str) {
        let mut s = String::from(self.as_str());
        s.push_str(more);
        *self = Glyph::new(&s);
    }
}

/// One screen cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    text: Glyph,
    width: u8,
    style: Style,
}

impl Cell {
    /// A blank (one space) cell of a style.
    pub fn blank(style: Style) -> Cell {
        Cell { text: Glyph::new(" "), width: 1, style }
    }

    fn continuation(style: Style) -> Cell {
        Cell { text: Glyph::new(""), width: 0, style }
    }

    /// A cell no buffer cell equals: the renderer's "the terminal shows something unknown".
    pub(crate) fn unknown() -> Cell {
        Cell { text: Glyph::new(""), width: 1, style: Style::NORMAL }
    }

    /// The grapheme cluster ("" for the right half of a wide character).
    pub fn text(&self) -> &str {
        self.text.as_str()
    }

    /// Display columns of this cell's head: 1 or 2; 0 for the right half of a wide character.
    pub fn width(&self) -> usize {
        self.width as usize
    }

    /// True for the right half of a wide character.
    pub fn is_continuation(&self) -> bool {
        self.width == 0
    }

    /// True for a plain space.
    pub fn is_blank(&self) -> bool {
        self.width == 1 && self.text.as_str() == " "
    }

    /// The cell's style.
    pub fn style(&self) -> Style {
        self.style
    }
}

/// A rectangle of cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Left column.
    pub x: usize,
    /// Top row.
    pub y: usize,
    /// Columns.
    pub w: usize,
    /// Rows.
    pub h: usize,
}

impl Rect {
    /// A rectangle.
    pub const fn new(x: usize, y: usize, w: usize, h: usize) -> Rect {
        Rect { x, y, w, h }
    }

    /// One past the last column.
    pub fn right(&self) -> usize {
        self.x + self.w
    }

    /// One past the last row.
    pub fn bottom(&self) -> usize {
        self.y + self.h
    }

    /// The part both rectangles cover (width or height 0 when they do not meet).
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right()).max(x);
        let b = self.bottom().min(o.bottom()).max(y);
        Rect { x, y, w: r - x, h: b - y }
    }
}

/// What was under a rectangle, to put back exactly (`Buffer::save`, `Buffer::restore`).
#[derive(Clone, Debug)]
pub struct Saved {
    rect: Rect,
    cells: Vec<Cell>,
}

impl Saved {
    /// The rectangle saved: the one asked for, widened by a column on a side where it would
    /// have cut a wide character in half.
    pub fn rect(&self) -> Rect {
        self.rect
    }
}

/// The placeholder shown for a control character.
fn placeholder(c: char) -> char {
    match c as u32 {
        n @ 0..=0x1F => char::from_u32(0x2400 + n).unwrap_or('\u{FFFD}'),
        0x7F => '\u{2421}',
        _ => '\u{FFFD}',
    }
}

fn is_control(c: char) -> bool {
    let n = c as u32;
    n < 0x20 || (0x7F..=0x9F).contains(&n)
}

/// A grid of cells of the terminal's size, with a clip region and a cursor position.
#[derive(Clone, Debug)]
pub struct Buffer {
    w: usize,
    h: usize,
    cells: Vec<Cell>,
    clip: Rect,
    clips: Vec<Rect>,
    cursor: Option<(usize, usize)>,
}

impl Buffer {
    /// A blank buffer of `w` columns and `h` rows, plain style.
    pub fn new(w: usize, h: usize) -> Buffer {
        Buffer {
            w,
            h,
            cells: vec![Cell::blank(Style::NORMAL); w * h],
            clip: Rect::new(0, 0, w, h),
            clips: Vec::new(),
            cursor: None,
        }
    }

    /// Columns.
    pub fn width(&self) -> usize {
        self.w
    }

    /// Rows.
    pub fn height(&self) -> usize {
        self.h
    }

    /// The cell at a column and row, if on the screen.
    pub fn cell(&self, x: usize, y: usize) -> Option<&Cell> {
        if x < self.w && y < self.h {
            Some(&self.cells[y * self.w + x])
        } else {
            None
        }
    }

    pub(crate) fn cells(&self) -> &[Cell] {
        &self.cells
    }

    /// Change the size.  Cells that still fit are kept (a wide character cut by the new right
    /// edge becomes a blank); the clip region and its stack are reset.
    pub fn resize(&mut self, w: usize, h: usize) {
        let mut cells = vec![Cell::blank(Style::NORMAL); w * h];
        for y in 0..h.min(self.h) {
            for x in 0..w.min(self.w) {
                cells[y * w + x] = self.cells[y * self.w + x].clone();
            }
            if w < self.w && w > 0 && cells[y * w + w - 1].width == 2 {
                let st = cells[y * w + w - 1].style;
                cells[y * w + w - 1] = Cell::blank(st);
            }
        }
        self.w = w;
        self.h = h;
        self.cells = cells;
        self.clip = Rect::new(0, 0, w, h);
        self.clips.clear();
        if let Some((cx, cy)) = self.cursor {
            if cx >= w || cy >= h {
                self.cursor = None;
            }
        }
    }

    /// Where the terminal's cursor should sit and show, or `None` to hide it.
    pub fn set_cursor(&mut self, at: Option<(usize, usize)>) {
        self.cursor = at;
    }

    /// The wanted cursor position.
    pub fn cursor(&self) -> Option<(usize, usize)> {
        self.cursor
    }

    /// Blank the whole buffer in a style (the clip region is ignored).
    pub fn clear(&mut self, style: Style) {
        for c in self.cells.iter_mut() {
            *c = Cell::blank(style);
        }
    }

    /// The clip region now in force.
    pub fn clip(&self) -> Rect {
        self.clip
    }

    /// Narrow the clip region to its overlap with `r`; every write after this stays inside it
    /// until [`Buffer::pop_clip`].
    pub fn push_clip(&mut self, r: Rect) {
        self.clips.push(self.clip);
        self.clip = self.clip.intersect(&r);
    }

    /// Go back to the clip region before the last [`Buffer::push_clip`].
    pub fn pop_clip(&mut self) {
        if let Some(c) = self.clips.pop() {
            self.clip = c;
        }
    }

    fn unpair(&mut self, x: usize, idx: usize) {
        let wd = self.cells[idx].width;
        if wd == 0 {
            if x > 0 && self.cells[idx - 1].width == 2 {
                let s = self.cells[idx - 1].style;
                self.cells[idx - 1] = Cell::blank(s);
            }
        } else if wd == 2 && x + 1 < self.w {
            let s = self.cells[idx + 1].style;
            self.cells[idx + 1] = Cell::blank(s);
        }
    }

    fn put_glyph(&mut self, x: i32, y: i32, text: &str, w: usize, style: Style) -> Option<usize> {
        let c = self.clip;
        if y < c.y as i32 || y >= c.bottom() as i32 {
            return None;
        }
        let inside = |col: i32| col >= c.x as i32 && col < c.right() as i32;
        let row = y as usize * self.w;
        if w == 1 {
            if !inside(x) {
                return None;
            }
            let idx = row + x as usize;
            self.unpair(x as usize, idx);
            self.cells[idx] = Cell { text: Glyph::new(text), width: 1, style };
            return Some(idx);
        }
        let (a, b) = (inside(x), inside(x + 1));
        if a && b {
            let idx = row + x as usize;
            self.unpair(x as usize, idx);
            self.unpair(x as usize + 1, idx + 1);
            self.cells[idx] = Cell { text: Glyph::new(text), width: 2, style };
            self.cells[idx + 1] = Cell::continuation(style);
            return Some(idx);
        }
        // The wide character is cut by the clip edge: the half that shows is a space.
        for (on, col) in [(a, x), (b, x + 1)] {
            if on {
                let idx = row + col as usize;
                self.unpair(col as usize, idx);
                self.cells[idx] = Cell::blank(style);
            }
        }
        None
    }

    /// Draw `s` at column `x`, row `y` (either may be off the screen or the clip region; only
    /// the part inside is drawn).  Returns the column after the last character, so a caller can
    /// chain or measure.  Control characters are drawn as placeholders; combining marks join
    /// their base; a wide character cut by the clip edge, or overwritten by half, leaves a
    /// space where its other half was.
    pub fn put_str(&mut self, x: i32, y: i32, s: &str, style: Style) -> i32 {
        let mut cx = x;
        let mut last: Option<usize> = None;
        for g in graphemes(s) {
            let first = match g.chars().next() {
                Some(c) => c,
                None => continue,
            };
            if is_control(first) {
                for c in g.chars() {
                    let mut b = [0u8; 4];
                    let t = placeholder(c).encode_utf8(&mut b);
                    self.put_glyph(cx, y, t, 1, style);
                    last = None;
                    cx += 1;
                }
                continue;
            }
            let w = cluster_width(g).min(2);
            if w == 0 {
                // A zero-width cluster (a lone mark, a joiner): it joins the cell before it,
                // or, with none, sits on a dotted circle.
                if let Some(i) = last {
                    self.cells[i].text.push_str(g);
                } else {
                    let t = format!("\u{25CC}{g}");
                    last = self.put_glyph(cx, y, &t, 1, style);
                    cx += 1;
                }
                continue;
            }
            last = self.put_glyph(cx, y, g, w, style);
            cx += w as i32;
        }
        cx
    }

    /// Fill a rectangle (inside the clip region) with a character repeated.
    pub fn fill(&mut self, r: Rect, ch: char, style: Style) {
        let mut b = [0u8; 4];
        let t: &str = ch.encode_utf8(&mut b);
        let t = if is_control(ch) { placeholder(ch).encode_utf8(&mut [0u8; 4]).to_string() } else { t.to_string() };
        let w = cluster_width(&t).clamp(1, 2);
        self.push_clip(r);
        for y in r.y..r.bottom() {
            let mut cx = r.x;
            while cx < r.right() {
                self.put_glyph(cx as i32, y as i32, &t, w, style);
                cx += w;
            }
        }
        self.pop_clip();
    }

    /// Draw a single-line box with its corners at the edges of `r` (at least 2 by 2), and an
    /// optional title set into the top edge.  The inside is not touched.
    pub fn frame(&mut self, r: Rect, style: Style, title: Option<&str>) {
        if r.w < 2 || r.h < 2 {
            return;
        }
        let (x, y, x2, y2) = (r.x as i32, r.y as i32, (r.right() - 1) as i32, (r.bottom() - 1) as i32);
        for cx in x + 1..x2 {
            self.put_str(cx, y, "\u{2500}", style);
            self.put_str(cx, y2, "\u{2500}", style);
        }
        for cy in y + 1..y2 {
            self.put_str(x, cy, "\u{2502}", style);
            self.put_str(x2, cy, "\u{2502}", style);
        }
        self.put_str(x, y, "\u{250C}", style);
        self.put_str(x2, y, "\u{2510}", style);
        self.put_str(x, y2, "\u{2514}", style);
        self.put_str(x2, y2, "\u{2518}", style);
        if let Some(t) = title {
            if r.w > 4 {
                let inner = Rect::new(r.x + 2, r.y, r.w - 4, 1);
                self.push_clip(inner);
                let end = self.put_str(x + 2, y, &format!(" {t} "), style);
                let _ = end;
                self.pop_clip();
            }
        }
    }

    /// Remember what is under `r` (ignoring the clip region) so [`Buffer::restore`] can put it
    /// back exactly.  The rectangle is widened by a column on a side where it would cut a wide
    /// character, so a pop-up that pads such a character leaves nothing behind.
    pub fn save(&mut self, r: Rect) -> Saved {
        let full = Rect::new(0, 0, self.w, self.h);
        let mut r = r.intersect(&full);
        if r.w > 0 && r.h > 0 {
            let (mut x0, mut x1) = (r.x, r.right());
            loop {
                let mut changed = false;
                for y in r.y..r.bottom() {
                    if x0 > 0 && self.cells[y * self.w + x0].width == 0 {
                        x0 -= 1;
                        changed = true;
                    }
                    if x1 < self.w && self.cells[y * self.w + x1 - 1].width == 2 {
                        x1 += 1;
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
            r = Rect::new(x0, r.y, x1 - x0, r.h);
        }
        let mut cells = Vec::with_capacity(r.w * r.h);
        for y in r.y..r.bottom() {
            cells.extend_from_slice(&self.cells[y * self.w + r.x..y * self.w + r.right()]);
        }
        Saved { rect: r, cells }
    }

    /// Put back what [`Buffer::save`] kept (ignoring the clip region).  If something outside the
    /// rectangle was drawn since, so that a restored half of a wide character no longer meets
    /// its other half, the orphan half becomes a space: the buffer never holds half a character.
    pub fn restore(&mut self, s: &Saved) {
        let r = s.rect;
        for (i, y) in (r.y..r.bottom()).enumerate() {
            if y >= self.h {
                break;
            }
            for (j, x) in (r.x..r.right()).enumerate() {
                if x < self.w {
                    self.cells[y * self.w + x] = s.cells[i * r.w + j].clone();
                }
            }
            let row = y * self.w;
            if r.x > 0 && r.x < self.w {
                let (l, c) = (self.cells[row + r.x - 1].width, self.cells[row + r.x].width);
                if c == 0 && l != 2 {
                    let st = self.cells[row + r.x].style;
                    self.cells[row + r.x] = Cell::blank(st);
                } else if l == 2 && c != 0 {
                    let st = self.cells[row + r.x - 1].style;
                    self.cells[row + r.x - 1] = Cell::blank(st);
                }
            }
            let x1 = r.right().min(self.w);
            if x1 > r.x && x1 < self.w {
                let (inner, o) = (self.cells[row + x1 - 1].width, self.cells[row + x1].width);
                if o == 0 && inner != 2 {
                    let st = self.cells[row + x1].style;
                    self.cells[row + x1] = Cell::blank(st);
                } else if inner == 2 && o != 0 {
                    let st = self.cells[row + x1 - 1].style;
                    self.cells[row + x1 - 1] = Cell::blank(st);
                }
            }
        }
    }

    /// True when every wide character has both halves and no continuation is alone.  A
    /// buffer built through this API always is; tests and debug builds can check.
    pub fn is_consistent(&self) -> bool {
        (0..self.h).all(|y| {
            (0..self.w).all(|x| {
                let c = &self.cells[y * self.w + x];
                match c.width {
                    2 => x + 1 < self.w && self.cells[y * self.w + x + 1].width == 0,
                    0 => x > 0 && self.cells[y * self.w + x - 1].width == 2,
                    _ => true,
                }
            })
        })
    }

    /// The text of a row as a string (continuation cells add nothing), for tests and logs.
    pub fn row_text(&self, y: usize) -> String {
        let mut s = String::new();
        if y < self.h {
            for c in &self.cells[y * self.w..(y + 1) * self.w] {
                s.push_str(c.text());
            }
        }
        s
    }
}
