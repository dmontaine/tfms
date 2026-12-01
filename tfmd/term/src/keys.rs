// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Key input: bytes from the terminal to named events.
//!
//! [`KeyDecoder`] is fed bytes and a clock (milliseconds, from the caller) and appends
//! [`Event`]s.  It waits for nothing itself: a lone `Esc` is told from the start of a sequence
//! by the caller's timeout - bytes that are an incomplete sequence wait, and the caller calls
//! [`KeyDecoder::tick`] with the clock; once the timeout has passed since the first waiting byte
//! the waiting bytes are decoded as they stand (`Esc` on its own, then the rest as typing).
//!
//! Typing is UTF-8: bytes 128 and up are characters.  Invalid UTF-8 is never dropped: each bad
//! byte run becomes one `U+FFFD`.  A bracketed paste is ONE [`Event::Paste`].  Sequences the
//! decoder does not know are consumed and produce no event.

/// Modifier bits of a key or mouse event.
pub mod mods {
    /// Shift.
    pub const SHIFT: u8 = 1;
    /// Alt (Meta).
    pub const ALT: u8 = 2;
    /// Control.
    pub const CTRL: u8 = 4;
}
use mods::{ALT, CTRL, SHIFT};

/// What key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    /// A character typed (with `ctrl` / `alt` in the modifiers when held).
    Char(char),
    /// Cursor up.
    Up,
    /// Cursor down.
    Down,
    /// Cursor left.
    Left,
    /// Cursor right.
    Right,
    /// Home.
    Home,
    /// End.
    End,
    /// Page up.
    PgUp,
    /// Page down.
    PgDn,
    /// Insert.
    Ins,
    /// Delete.
    Del,
    /// Backspace.
    Bs,
    /// Tab.
    Tab,
    /// Shift-Tab.
    BTab,
    /// Enter (carriage return).
    Enter,
    /// Escape.
    Esc,
    /// A function key, 1 to 20.
    F(u8),
}

/// A key and the modifiers held with it ([`mods`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    /// Which key.
    pub code: Code,
    /// Modifier bits.
    pub mods: u8,
}

const NAMED: [(&str, Code); 16] = [
    ("up", Code::Up),
    ("down", Code::Down),
    ("left", Code::Left),
    ("right", Code::Right),
    ("home", Code::Home),
    ("end", Code::End),
    ("pgup", Code::PgUp),
    ("pgdn", Code::PgDn),
    ("ins", Code::Ins),
    ("del", Code::Del),
    ("bs", Code::Bs),
    ("tab", Code::Tab),
    ("btab", Code::BTab),
    ("enter", Code::Enter),
    ("esc", Code::Esc),
    ("space", Code::Char(' ')),
];

impl Key {
    /// A key with no modifiers.
    pub const fn plain(code: Code) -> Key {
        Key { code, mods: 0 }
    }

    /// The name programs use: `up`, `f5`, `ctrl.a`, `alt.x`, `ctrl.up`, `space`, or the
    /// character itself (`e`, `é`, `日`).  Modifiers come in the order ctrl, alt, shift.
    pub fn name(&self) -> String {
        let mut s = String::new();
        for (m, p) in [(CTRL, "ctrl."), (ALT, "alt."), (SHIFT, "shift.")] {
            if self.mods & m != 0 {
                s.push_str(p);
            }
        }
        match self.code {
            Code::Char(' ') => s.push_str("space"),
            Code::Char(c) => s.push(c),
            Code::F(n) => s.push_str(&format!("f{n}")),
            c => s.push_str(NAMED.iter().find(|(_, k)| *k == c).map_or("?", |(n, _)| n)),
        }
        s
    }

    /// The key of a name written as [`Key::name`] writes it.
    pub fn from_name(name: &str) -> Option<Key> {
        let mut rest = name;
        let mut m = 0u8;
        loop {
            let mut stripped = false;
            for (bit, p) in [(CTRL, "ctrl."), (ALT, "alt."), (SHIFT, "shift.")] {
                if let Some(r) = rest.strip_prefix(p) {
                    if r.is_empty() {
                        break;
                    }
                    m |= bit;
                    rest = r;
                    stripped = true;
                }
            }
            if !stripped {
                break;
            }
        }
        if let Some((_, c)) = NAMED.iter().find(|(n, _)| *n == rest) {
            return Some(Key { code: *c, mods: m });
        }
        if let Some(n) = rest.strip_prefix('f').and_then(|d| d.parse::<u8>().ok()) {
            if (1..=20).contains(&n) {
                return Some(Key { code: Code::F(n), mods: m });
            }
        }
        let mut it = rest.chars();
        match (it.next(), it.next()) {
            (Some(c), None) => Some(Key { code: Code::Char(c), mods: m }),
            _ => None,
        }
    }
}

/// Which mouse button, or the wheel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// Left button.
    Left,
    /// Middle button.
    Middle,
    /// Right button.
    Right,
    /// No button (movement only).
    None,
    /// Wheel up.
    WheelUp,
    /// Wheel down.
    WheelDown,
    /// Wheel left.
    WheelLeft,
    /// Wheel right.
    WheelRight,
}

/// What the mouse did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseKind {
    /// A button went down (a wheel step is a press of a wheel button).
    Press,
    /// A button came up.
    Release,
    /// Moved with a button held.
    Drag,
    /// Moved with no button.
    Move,
}

/// A mouse report (SGR 1006), cell coordinates counted from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mouse {
    /// What happened.
    pub kind: MouseKind,
    /// Which button.
    pub button: Button,
    /// Column.
    pub x: usize,
    /// Row.
    pub y: usize,
    /// Modifier bits.
    pub mods: u8,
}

/// One thing the person did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A key or a typed character.
    Key(Key),
    /// A mouse report.
    Mouse(Mouse),
    /// A whole bracketed paste, as text (invalid UTF-8 shown as `U+FFFD`).
    Paste(String),
    /// The terminal changed size (an in-band size report, or built by the caller on SIGWINCH).
    Resize {
        /// Columns.
        cols: usize,
        /// Rows.
        rows: usize,
    },
    /// The terminal window gained or lost focus.
    Focus(bool),
}

impl Event {
    /// A name for the event: the key's name, or `mouse`, `paste`, `resize`, `focus`.
    pub fn name(&self) -> String {
        match self {
            Event::Key(k) => k.name(),
            Event::Mouse(_) => "mouse".into(),
            Event::Paste(_) => "paste".into(),
            Event::Resize { .. } => "resize".into(),
            Event::Focus(_) => "focus".into(),
        }
    }
}

enum Parsed {
    Need,
    Skip(usize),
    Ev(usize, Event),
    PasteStart(usize),
}

fn key(n: usize, code: Code, mods: u8) -> Parsed {
    Parsed::Ev(n, Event::Key(Key { code, mods }))
}

/// xterm modifier parameter (1 + bits) to our bits; Meta counts as Alt.
fn xmods(p: Option<u32>) -> u8 {
    let b = p.unwrap_or(1).saturating_sub(1);
    let mut m = 0;
    if b & 1 != 0 {
        m |= SHIFT;
    }
    if b & 10 != 0 {
        m |= ALT;
    }
    if b & 4 != 0 {
        m |= CTRL;
    }
    m
}

fn parse_plain(b: &[u8], fin: bool, m: u8) -> Parsed {
    let b0 = b[0];
    match b0 {
        0 => key(1, Code::Char(' '), m | CTRL),
        8 | 0x7F => key(1, Code::Bs, m),
        9 => key(1, Code::Tab, m),
        13 => key(1, Code::Enter, m),
        1..=26 => key(1, Code::Char((b'a' + b0 - 1) as char), m | CTRL),
        28..=31 => key(1, Code::Char(['\\', ']', '^', '_'][(b0 - 28) as usize]), m | CTRL),
        27 => key(1, Code::Esc, m),
        32..=126 => key(1, Code::Char(b0 as char), m),
        _ => {
            let n = b.len().min(4);
            match std::str::from_utf8(&b[..n]) {
                Ok(s) => {
                    let c = s.chars().next().unwrap_or('\u{FFFD}');
                    key(c.len_utf8(), Code::Char(c), m)
                }
                Err(e) if e.valid_up_to() > 0 => {
                    let s = std::str::from_utf8(&b[..e.valid_up_to()]).unwrap_or("");
                    let c = s.chars().next().unwrap_or('\u{FFFD}');
                    key(c.len_utf8(), Code::Char(c), m)
                }
                Err(e) => match e.error_len() {
                    Some(k) => key(k, Code::Char('\u{FFFD}'), m),
                    None if fin => key(n, Code::Char('\u{FFFD}'), m),
                    None => Parsed::Need,
                },
            }
        }
    }
}

fn parse_ss3(b: &[u8], fin: bool) -> Parsed {
    if b.len() < 3 {
        return if fin { key(2, Code::Char('O'), ALT) } else { Parsed::Need };
    }
    let mut i = 2;
    let mut m = 0;
    if b[2].is_ascii_digit() {
        if b.len() < 4 {
            return if fin { Parsed::Skip(b.len()) } else { Parsed::Need };
        }
        m = xmods(Some((b[2] - b'0') as u32));
        i = 3;
    }
    let code = match b[i] {
        b'A' => Code::Up,
        b'B' => Code::Down,
        b'C' => Code::Right,
        b'D' => Code::Left,
        b'H' => Code::Home,
        b'F' => Code::End,
        b'P' => Code::F(1),
        b'Q' => Code::F(2),
        b'R' => Code::F(3),
        b'S' => Code::F(4),
        b'M' => Code::Enter,
        _ => return Parsed::Skip(i + 1),
    };
    key(i + 1, code, m)
}

fn tilde_key(n: u32) -> Option<Code> {
    Some(match n {
        1 | 7 => Code::Home,
        2 => Code::Ins,
        3 => Code::Del,
        4 | 8 => Code::End,
        5 => Code::PgUp,
        6 => Code::PgDn,
        11..=15 => Code::F((n - 10) as u8),
        17..=21 => Code::F((n - 11) as u8),
        23 | 24 => Code::F((n - 12) as u8),
        25 | 26 => Code::F((n - 12) as u8),
        28 | 29 => Code::F((n - 13) as u8),
        31..=34 => Code::F((n - 14) as u8),
        _ => return None,
    })
}

fn mouse_event(code: u32, x: u32, y: u32, press: bool) -> Event {
    let mut m = 0;
    if code & 4 != 0 {
        m |= SHIFT;
    }
    if code & 8 != 0 {
        m |= ALT;
    }
    if code & 16 != 0 {
        m |= CTRL;
    }
    let base = code & 3;
    let (kind, button) = if code & 64 != 0 {
        let b = [Button::WheelUp, Button::WheelDown, Button::WheelLeft, Button::WheelRight][base as usize];
        (MouseKind::Press, b)
    } else {
        let b = [Button::Left, Button::Middle, Button::Right, Button::None][base as usize];
        let k = if code & 32 != 0 {
            if base == 3 { MouseKind::Move } else { MouseKind::Drag }
        } else if press {
            MouseKind::Press
        } else {
            MouseKind::Release
        };
        (k, b)
    };
    Event::Mouse(Mouse { kind, button, x: x.saturating_sub(1) as usize, y: y.saturating_sub(1) as usize, mods: m })
}

fn parse_csi(b: &[u8], fin: bool) -> Parsed {
    let mut i = 2;
    while i < b.len() && (0x30..=0x3F).contains(&b[i]) {
        i += 1;
    }
    let pend = i;
    while i < b.len() && (0x20..=0x2F).contains(&b[i]) {
        i += 1;
    }
    if i >= b.len() {
        return if fin { key(1, Code::Esc, 0) } else { Parsed::Need };
    }
    let f = b[i];
    if !(0x40..=0x7E).contains(&f) {
        return Parsed::Skip(i);
    }
    if i == 2 && f == b'M' {
        // The old X10 mouse report: three bytes follow.
        if b.len() < 6 {
            return if fin { Parsed::Skip(b.len()) } else { Parsed::Need };
        }
        let cb = (b[3] as u32).saturating_sub(32);
        let press = cb & 3 != 3 || cb & 64 != 0;
        let ev = mouse_event(cb, (b[4] as u32).saturating_sub(32), (b[5] as u32).saturating_sub(32), press);
        return Parsed::Ev(6, ev);
    }
    if i == 2 && f == b'[' {
        // The Linux console's F1-F5: ESC [ [ A to E.
        if b.len() < 4 {
            return if fin { Parsed::Skip(b.len()) } else { Parsed::Need };
        }
        return match b[3] {
            c @ b'A'..=b'E' => key(4, Code::F(c - b'A' + 1), 0),
            _ => Parsed::Skip(4),
        };
    }
    let end = i + 1;
    let mut ptxt = &b[2..pend];
    let private = match ptxt.first() {
        Some(&c) if matches!(c, b'<' | b'?' | b'>' | b'=') => {
            ptxt = &ptxt[1..];
            Some(c)
        }
        _ => None,
    };
    let p: Vec<Option<u32>> = if ptxt.is_empty() {
        Vec::new()
    } else {
        ptxt.split(|&c| c == b';')
            .map(|s| {
                let s = s.split(|&c| c == b':').next().unwrap_or(&[]);
                std::str::from_utf8(s).ok().and_then(|t| t.parse::<u32>().ok())
            })
            .collect()
    };
    let p0 = p.first().copied().flatten();
    let p1 = p.get(1).copied().flatten();
    let p2 = p.get(2).copied().flatten();
    if private == Some(b'<') && (f == b'M' || f == b'm') {
        return match (p0, p1, p2) {
            (Some(c), Some(x), Some(y)) => Parsed::Ev(end, mouse_event(c, x, y, f == b'M')),
            _ => Parsed::Skip(end),
        };
    }
    if private.is_some() {
        return Parsed::Skip(end);
    }
    let m = xmods(p1);
    match f {
        b'A' => key(end, Code::Up, m),
        b'B' => key(end, Code::Down, m),
        b'C' => key(end, Code::Right, m),
        b'D' => key(end, Code::Left, m),
        b'H' => key(end, Code::Home, m),
        b'F' => key(end, Code::End, m),
        b'Z' => key(end, Code::BTab, 0),
        b'P' => key(end, Code::F(1), m),
        b'Q' => key(end, Code::F(2), m),
        b'S' => key(end, Code::F(4), m),
        b'R' if p0.is_none() || p0 == Some(1) => key(end, Code::F(3), m),
        b'~' => match p0 {
            Some(200) => Parsed::PasteStart(end),
            Some(n) => tilde_key(n).map_or(Parsed::Skip(end), |c| key(end, c, m)),
            None => Parsed::Skip(end),
        },
        b'u' => match p0.and_then(char::from_u32) {
            Some('\r') => key(end, Code::Enter, m),
            Some('\t') => key(end, Code::Tab, m),
            Some('\u{1b}') => key(end, Code::Esc, m),
            Some('\u{7f}') => key(end, Code::Bs, m),
            Some(c) => key(end, Code::Char(c), m),
            None => Parsed::Skip(end),
        },
        b'I' if p.is_empty() => Parsed::Ev(end, Event::Focus(true)),
        b'O' if p.is_empty() => Parsed::Ev(end, Event::Focus(false)),
        b't' if matches!(p0, Some(8) | Some(48)) => match (p1, p2) {
            (Some(r), Some(c)) => Parsed::Ev(end, Event::Resize { cols: c as usize, rows: r as usize }),
            _ => Parsed::Skip(end),
        },
        _ => Parsed::Skip(end),
    }
}

fn parse(b: &[u8], fin: bool) -> Parsed {
    if b[0] != 0x1B {
        return parse_plain(b, fin, 0);
    }
    if b.len() == 1 {
        return if fin { key(1, Code::Esc, 0) } else { Parsed::Need };
    }
    match b[1] {
        b'[' => parse_csi(b, fin),
        b'O' => parse_ss3(b, fin),
        0x1B => key(1, Code::Esc, 0),
        _ => match parse_plain(&b[1..], fin, ALT) {
            Parsed::Ev(n, e) => Parsed::Ev(n + 1, e),
            other => other,
        },
    }
}

const PASTE_END: &[u8] = b"\x1b[201~";

/// Decodes terminal input bytes into [`Event`]s.  No I/O, no clock of its own.
#[derive(Debug)]
pub struct KeyDecoder {
    buf: Vec<u8>,
    paste: Option<Vec<u8>>,
    since: Option<u64>,
    timeout: u64,
}

impl KeyDecoder {
    /// A decoder that decides a waiting `Esc` (or any incomplete sequence) is complete as it
    /// stands after `esc_timeout_ms` milliseconds of the caller's clock.
    pub fn new(esc_timeout_ms: u64) -> KeyDecoder {
        KeyDecoder { buf: Vec::new(), paste: None, since: None, timeout: esc_timeout_ms }
    }

    /// Feed bytes read from the terminal at time `now_ms`; events are appended to `out`.
    pub fn feed(&mut self, bytes: &[u8], now_ms: u64, out: &mut Vec<Event>) {
        let before = self.buf.len() + bytes.len();
        self.buf.extend_from_slice(bytes);
        self.run(false, out);
        if self.buf.is_empty() || self.paste.is_some() {
            self.since = None;
        } else if self.buf.len() < before || self.since.is_none() {
            self.since = Some(now_ms);
        }
    }

    /// Tell the decoder the time.  Waiting bytes whose timeout has passed are decoded as they
    /// stand (a lone `Esc` becomes the `esc` key).
    pub fn tick(&mut self, now_ms: u64, out: &mut Vec<Event>) {
        if let Some(s) = self.since {
            if now_ms.saturating_sub(s) >= self.timeout {
                self.run(true, out);
                self.since = None;
            }
        }
    }

    /// The time at which [`KeyDecoder::tick`] will decide waiting bytes, if any wait: the
    /// caller's read timeout.
    pub fn deadline(&self) -> Option<u64> {
        self.since.map(|s| s + self.timeout)
    }

    /// True while a bracketed paste is being collected.
    pub fn in_paste(&self) -> bool {
        self.paste.is_some()
    }

    fn run(&mut self, fin: bool, out: &mut Vec<Event>) {
        loop {
            if let Some(p) = self.paste.as_mut() {
                if let Some(i) = self.buf.windows(PASTE_END.len()).position(|w| w == PASTE_END) {
                    p.extend_from_slice(&self.buf[..i]);
                    self.buf.drain(..i + PASTE_END.len());
                    let text = String::from_utf8_lossy(p).into_owned();
                    self.paste = None;
                    out.push(Event::Paste(text));
                    continue;
                }
                // Keep a possible start of the end marker; the rest is paste text.
                let keep = (1..PASTE_END.len().min(self.buf.len() + 1))
                    .rev()
                    .find(|&k| self.buf.ends_with(&PASTE_END[..k]))
                    .unwrap_or(0);
                let take = self.buf.len() - keep;
                p.extend_from_slice(&self.buf[..take]);
                self.buf.drain(..take);
                return;
            }
            if self.buf.is_empty() {
                return;
            }
            match parse(&self.buf, fin) {
                Parsed::Need => return,
                Parsed::Skip(n) => {
                    self.buf.drain(..n);
                }
                Parsed::Ev(n, e) => {
                    self.buf.drain(..n);
                    out.push(e);
                }
                Parsed::PasteStart(n) => {
                    self.buf.drain(..n);
                    self.paste = Some(Vec::new());
                }
            }
        }
    }
}
