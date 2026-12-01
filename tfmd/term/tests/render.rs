// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

mod common;

use common::{assert_same, Emu};
use term::{attr, Buffer, Caps, ColorLevel, Rect, Renderer, Role, Setup, Style, Theme};

const LEVELS: [ColorLevel; 4] = [ColorLevel::Mono, ColorLevel::Ansi8, ColorLevel::Ansi256, ColorLevel::TrueColor];

fn caps(color: ColorLevel) -> Caps {
    Caps { color, erase_line: true, sync: false }
}

/// Render and feed the emulated terminal; returns the bytes.
fn show(r: &mut Renderer, emu: &mut Emu, b: &Buffer) -> Vec<u8> {
    let mut out = Vec::new();
    let fr = r.render(b, &mut out);
    assert_eq!(fr.bytes, out.len());
    emu.feed(&out);
    out
}

#[test]
fn nothing_changed_emits_nothing() {
    let mut b = Buffer::new(40, 10);
    b.put_str(2, 2, "Hello 日本 e\u{301}", Style::new(Role::Highlight));
    b.set_cursor(Some((5, 5)));
    let mut r = Renderer::new(caps(ColorLevel::Ansi256));
    let mut emu = Emu::new(40, 10);
    let first = show(&mut r, &mut emu, &b);
    assert!(!first.is_empty());
    assert_same(&emu, &b, r.theme(), ColorLevel::Ansi256, "first");
    let again = show(&mut r, &mut emu, &b);
    assert!(again.is_empty(), "second render emitted {again:?}");
    // Writing the same text again changes nothing either.
    b.put_str(2, 2, "Hello 日本 e\u{301}", Style::new(Role::Highlight));
    assert!(show(&mut r, &mut emu, &b).is_empty());
    assert_eq!(r.frames(), 3);
}

#[test]
fn one_changed_cell_emits_only_that_run() {
    let mut b = Buffer::new(80, 24);
    let mut r = Renderer::new(caps(ColorLevel::Ansi256));
    let mut emu = Emu::new(80, 24);
    show(&mut r, &mut emu, &b); // an empty screen: the cursor is left at (0,0)
    b.put_str(10, 5, "Z", Style::NORMAL);
    let out = show(&mut r, &mut emu, &b);
    assert_eq!(out, b"\x1b[6;11HZ");
    assert_same(&emu, &b, r.theme(), ColorLevel::Ansi256, "one cell");
    // Next to it: the cursor is right after, so no move at all.
    b.put_str(11, 5, "Y", Style::NORMAL);
    let out = show(&mut r, &mut emu, &b);
    assert_eq!(out, b"Y");
    // A styled change: one SGR in, one out.
    b.put_str(12, 5, "W", Style::new(Role::Error));
    let out = show(&mut r, &mut emu, &b);
    assert_eq!(out, b"\x1b[1;38;5;231;48;5;124mW");
    assert_same(&emu, &b, r.theme(), ColorLevel::Ansi256, "styled");
}

#[test]
fn near_changes_are_joined_and_far_ones_are_not() {
    let mut r = Renderer::new(caps(ColorLevel::Ansi256));
    let mut emu = Emu::new(80, 3);
    let mut b = Buffer::new(80, 3);
    b.put_str(0, 1, "0123456789", Style::NORMAL);
    show(&mut r, &mut emu, &b);
    b.put_str(2, 1, "a", Style::NORMAL);
    b.put_str(5, 1, "b", Style::NORMAL);
    let mut out = Vec::new();
    let fr = r.render(&b, &mut out);
    emu.feed(&out);
    assert_eq!(fr.moves, 1, "{out:?}");
    assert_eq!(out, b"\x1b[8Da34b");
    assert_same(&emu, &b, r.theme(), ColorLevel::Ansi256, "near");
    b.put_str(1, 1, "x", Style::NORMAL);
    b.put_str(40, 1, "y", Style::NORMAL);
    let mut out = Vec::new();
    let fr = r.render(&b, &mut out);
    emu.feed(&out);
    assert_eq!(fr.moves, 2, "{out:?}");
    assert_eq!(fr.cells, 2);
    assert_same(&emu, &b, r.theme(), ColorLevel::Ansi256, "far");
}

#[test]
fn a_blank_tail_is_erased_with_el() {
    let mut r = Renderer::new(caps(ColorLevel::Ansi256));
    let mut emu = Emu::new(60, 2);
    let mut b = Buffer::new(60, 2);
    b.put_str(0, 0, "a long line of text that fills most of the width....", Style::NORMAL);
    show(&mut r, &mut emu, &b);
    b.fill(Rect::new(10, 0, 50, 1), ' ', Style::NORMAL);
    let out = show(&mut r, &mut emu, &b);
    assert!(out.ends_with(b"\x1b[K"), "{:?}", String::from_utf8_lossy(&out));
    assert!(out.len() < 12);
    assert_same(&emu, &b, r.theme(), ColorLevel::Ansi256, "el");
    // With the option off the spaces are written.
    let mut r = Renderer::new(Caps { erase_line: false, ..caps(ColorLevel::Ansi256) });
    let mut emu = Emu::new(60, 2);
    let mut b = Buffer::new(60, 2);
    b.put_str(0, 0, "a long line of text that fills most of the width....", Style::NORMAL);
    show(&mut r, &mut emu, &b);
    b.fill(Rect::new(10, 0, 50, 1), ' ', Style::NORMAL);
    let out = show(&mut r, &mut emu, &b);
    assert!(!out.windows(3).any(|w| w == b"\x1b[K"));
    assert_same(&emu, &b, r.theme(), ColorLevel::Ansi256, "no el");
}

#[test]
fn el_is_not_used_where_it_would_not_match() {
    // A reversed blank tail: a real terminal erases without the reverse, so spaces are written.
    let mut r = Renderer::new(caps(ColorLevel::Mono));
    let mut emu = Emu::new(30, 1);
    let mut b = Buffer::new(30, 1);
    b.put_str(0, 0, "some text here and there..", Style::NORMAL);
    show(&mut r, &mut emu, &b);
    b.fill(Rect::new(4, 0, 26, 1), ' ', Style::new(Role::Bar));
    let out = show(&mut r, &mut emu, &b);
    assert!(!out.windows(3).any(|w| w == b"\x1b[K"));
    assert_same(&emu, &b, r.theme(), ColorLevel::Mono, "reverse tail");
}

#[test]
fn a_full_redraw_on_request_and_on_resize() {
    let mut r = Renderer::new(caps(ColorLevel::TrueColor));
    let mut emu = Emu::new(30, 5);
    let mut b = Buffer::new(30, 5);
    b.put_str(0, 0, "title", Style::new(Role::Bar));
    b.put_str(3, 2, "日本語", Style::new(Role::Success));
    let first = r.render(&b, &mut Vec::new());
    assert!(first.full);
    // Really send the first frame to a dirty terminal.
    let mut r = Renderer::new(caps(ColorLevel::TrueColor));
    let out = show(&mut r, &mut emu, &b);
    assert!(out.starts_with(b"\x1b[m\x1b[H\x1b[2J"));
    assert_same(&emu, &b, r.theme(), ColorLevel::TrueColor, "first");
    // Disturb the terminal; only a requested full redraw repairs it.
    emu = Emu::new(30, 5);
    assert!(show(&mut r, &mut emu, &b).is_empty());
    r.request_full();
    let mut out = Vec::new();
    let fr = r.render(&b, &mut out);
    assert!(fr.full && out.windows(4).any(|w| w == b"\x1b[2J"));
    emu.feed(&out);
    assert_same(&emu, &b, r.theme(), ColorLevel::TrueColor, "requested");
    // A new size clears and redraws by itself.
    b.resize(40, 8);
    b.put_str(30, 7, "end", Style::NORMAL);
    let mut emu = Emu::new(40, 8);
    let mut out = Vec::new();
    let fr = r.render(&b, &mut out);
    assert!(fr.full);
    emu.feed(&out);
    assert_same(&emu, &b, r.theme(), ColorLevel::TrueColor, "resized");
    // The next one is a difference again.
    assert!(!r.render(&b, &mut Vec::new()).full);
}

#[test]
fn the_cursor_is_placed_shown_and_hidden_only_when_it_changes() {
    let mut r = Renderer::new(caps(ColorLevel::Mono));
    let mut b = Buffer::new(20, 4);
    let mut out = Vec::new();
    r.render(&b, &mut out);
    assert!(out.ends_with(b"\x1b[?25l"));
    b.set_cursor(Some((7, 2)));
    out.clear();
    r.render(&b, &mut out);
    assert_eq!(out, b"\x1b[3;8H\x1b[?25h");
    out.clear();
    r.render(&b, &mut out);
    assert!(out.is_empty());
    b.set_cursor(Some((8, 2)));
    out.clear();
    r.render(&b, &mut out);
    assert_eq!(out, b"\x1b[C");
    b.set_cursor(None);
    out.clear();
    r.render(&b, &mut out);
    assert_eq!(out, b"\x1b[?25l");
}

#[test]
fn setup_and_restore_bytes() {
    let mut r = Renderer::new(Caps::default());
    let mut out = Vec::new();
    r.enter(&Setup::default(), &mut out);
    let s = String::from_utf8(out).unwrap();
    for want in ["\x1b[?1049h", "\x1b[?7l", "\x1b[?25l", "\x1b[?2004h", "\x1b[?1006h"] {
        assert!(s.contains(want), "{want:?} missing");
    }
    let mut out = Vec::new();
    r.leave(&Setup::default(), &mut out);
    let s = String::from_utf8(out).unwrap();
    for want in ["\x1b[?1049l", "\x1b[?7h", "\x1b[?25h", "\x1b[?2004l", "\x1b[?1006l"] {
        assert!(s.contains(want), "{want:?} missing");
    }
}

#[test]
fn control_bytes_are_shown_and_never_sent() {
    let mut r = Renderer::new(caps(ColorLevel::Ansi256));
    let mut b = Buffer::new(40, 3);
    b.put_str(0, 0, "evil\x1b[2J\x1b[31mred\x07\x08\r\n\u{9b}31m end", Style::NORMAL);
    b.put_str(0, 1, "\x1b]0;title\x07", Style::NORMAL);
    let mut emu = Emu::new(40, 3); // panics on any control byte it is sent
    let out = show(&mut r, &mut emu, &b);
    assert!(!out.windows(5).any(|w| w == b"\x1b[31m"));
    // The only 2J is the renderer's own full clear, at the very start.
    assert_eq!(out.windows(4).filter(|w| *w == b"\x1b[2J").count(), 1);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("evil\u{241B}[2J\u{241B}[31mred\u{2407}\u{2408}\u{240D}\u{240A}\u{FFFD}31m end"), "{text:?}");
    assert!(text.contains("\u{241B}]0;title\u{2407}"));
    for c in text.chars() {
        let n = c as u32;
        assert!(!(0x80..=0x9F).contains(&n) && n != 0x7F && (n >= 0x20 || n == 0x1B || n == 0x0D || n == 0x08), "{n:#x}");
    }
    assert_same(&emu, &b, r.theme(), ColorLevel::Ansi256, "controls");
}

#[test]
fn styles_by_role_at_every_colour_level() {
    let t = Theme::standard();
    for role in Role::ALL {
        let mono = t.resolve(Style::new(role), ColorLevel::Mono);
        assert_eq!((mono.fg, mono.bg), (term::Color::Default, term::Color::Default), "{role:?}");
    }
    // In mono the roles that mean something look different from plain.
    for role in Role::ALL {
        if role != Role::Normal && role != Role::Frame {
            assert_ne!(t.resolve(Style::new(role), ColorLevel::Mono).flags, 0, "{role:?}");
        }
    }
    assert_eq!(t.resolve(Style::NORMAL, ColorLevel::TrueColor), term::Resolved::DEFAULT);
    assert!(matches!(t.resolve(Style::new(Role::Error), ColorLevel::Ansi8).bg, term::Color::Ansi8(1)));
    assert!(matches!(t.resolve(Style::new(Role::Error), ColorLevel::Ansi256).bg, term::Color::Ansi256(_)));
    assert!(matches!(t.resolve(Style::new(Role::Error), ColorLevel::TrueColor).bg, term::Color::Rgb(175, 0, 0)));
    assert_eq!(Role::from_name("warning"), Some(Role::Warning));
    assert_eq!(Role::from_name("nope"), None);
    // Extra flags add to the role's look.
    let s = Style::new(Role::Success).with(attr::UNDERLINE);
    assert!(t.resolve(s, ColorLevel::Mono).flags & attr::UNDERLINE != 0);
}

/// A tiny deterministic generator.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

#[test]
fn random_drawing_always_ends_with_the_terminal_matching_the_buffer() {
    const STRINGS: [&str; 14] = [
        "a", "hello", "日本語", "e\u{301}x", "😀", "ab日cd", "Zürich", "👨\u{200D}👩\u{200D}👧", "한글", "  ", "x\u{0308}\u{0323}y", "ｱｲｳ", "tab\there", "1234567890123456789",
    ];
    for level in LEVELS {
        for seed in 1..=3u64 {
            let (w, h) = (37, 9);
            let mut g = Lcg(seed * 7919 + level as u64);
            let mut r = Renderer::new(caps(level));
            let mut emu = Emu::new(w, h);
            let mut b = Buffer::new(w, h);
            let mut saved = None;
            for step in 0..120 {
                match g.below(9) {
                    0..=3 => {
                        let s = STRINGS[g.below(STRINGS.len())];
                        let role = Role::ALL[g.below(Role::ALL.len())];
                        let st = Style::new(role).with([0, attr::BOLD, attr::UNDERLINE, attr::REVERSE][g.below(4)]);
                        b.put_str(g.below(w + 8) as i32 - 4, g.below(h) as i32, s, st);
                    }
                    4 => {
                        let r0 = Rect::new(g.below(w), g.below(h), g.below(20), g.below(4));
                        let ch = ['.', ' ', '#', '日'][g.below(4)];
                        b.fill(r0, ch, Style::new(Role::ALL[g.below(12)]));
                    }
                    5 => {
                        let y = g.below(h);
                        let x = g.below(w);
                        b.fill(Rect::new(x, y, w - x, 1), ' ', Style::new(if g.below(2) == 0 { Role::Normal } else { Role::Bar }));
                    }
                    6 => {
                        let r0 = Rect::new(g.below(w - 6), g.below(h - 3), 6 + g.below(10), 3 + g.below(3));
                        saved = Some(b.save(r0));
                        b.push_clip(r0);
                        b.fill(r0, ' ', Style::new(Role::Bar));
                        b.frame(r0, Style::new(Role::Frame), Some("日本"));
                        b.put_str(r0.x as i32 - 1, r0.y as i32 + 1, "日日日日日日日日日日日日", Style::new(Role::Highlight));
                        b.pop_clip();
                    }
                    7 => {
                        if let Some(s) = saved.take() {
                            b.restore(&s);
                        }
                    }
                    _ => {
                        b.set_cursor(if g.below(3) == 0 { None } else { Some((g.below(w), g.below(h))) });
                    }
                }
                assert!(b.is_consistent(), "{level:?} seed {seed} step {step}: buffer holds half a wide character");
                if g.below(3) != 0 {
                    let before: Vec<String> = (0..h).map(|y| emu.row_text(y)).collect();
                    let out = show(&mut r, &mut emu, &b);
                    if let Err(m) = common::same(&emu, &b, r.theme(), level, &format!("{level:?} seed {seed} step {step}")) {
                        panic!("{m}\nterminal before: {before:#?}\nbytes: {:?}", String::from_utf8_lossy(&out));
                    }
                }
            }
            show(&mut r, &mut emu, &b);
            assert_same(&emu, &b, r.theme(), level, &format!("{level:?} seed {seed} end"));
            assert!(show(&mut r, &mut emu, &b).is_empty());
        }
    }
}
