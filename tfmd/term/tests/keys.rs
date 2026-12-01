// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

use term::{Button, Event, Key, KeyDecoder, Mouse, MouseKind};

/// Decode a whole byte string as it arrives in one read, then let the timeout pass.
fn decode(bytes: &[u8]) -> Vec<Event> {
    let mut d = KeyDecoder::new(50);
    let mut out = Vec::new();
    d.feed(bytes, 0, &mut out);
    d.tick(1000, &mut out);
    out
}

fn names(bytes: &[u8]) -> Vec<String> {
    decode(bytes).iter().map(|e| e.name()).collect()
}

fn one(bytes: &[u8]) -> String {
    let n = names(bytes);
    assert_eq!(n.len(), 1, "{bytes:?} gave {n:?}");
    n[0].clone()
}

#[test]
fn the_named_keys_in_xterm_and_vt220_forms() {
    let table: &[(&[u8], &str)] = &[
        // xterm
        (b"\x1b[A", "up"),
        (b"\x1b[B", "down"),
        (b"\x1b[C", "right"),
        (b"\x1b[D", "left"),
        (b"\x1b[H", "home"),
        (b"\x1b[F", "end"),
        (b"\x1b[2~", "ins"),
        (b"\x1b[3~", "del"),
        (b"\x1b[5~", "pgup"),
        (b"\x1b[6~", "pgdn"),
        (b"\x1bOP", "f1"),
        (b"\x1bOQ", "f2"),
        (b"\x1bOR", "f3"),
        (b"\x1bOS", "f4"),
        (b"\x1b[15~", "f5"),
        (b"\x1b[17~", "f6"),
        (b"\x1b[18~", "f7"),
        (b"\x1b[19~", "f8"),
        (b"\x1b[20~", "f9"),
        (b"\x1b[21~", "f10"),
        (b"\x1b[23~", "f11"),
        (b"\x1b[24~", "f12"),
        // application cursor mode (SS3) and the VT220 / rxvt forms
        (b"\x1bOA", "up"),
        (b"\x1bOB", "down"),
        (b"\x1bOC", "right"),
        (b"\x1bOD", "left"),
        (b"\x1bOH", "home"),
        (b"\x1bOF", "end"),
        (b"\x1b[1~", "home"),
        (b"\x1b[4~", "end"),
        (b"\x1b[7~", "home"),
        (b"\x1b[8~", "end"),
        (b"\x1b[11~", "f1"),
        (b"\x1b[12~", "f2"),
        (b"\x1b[13~", "f3"),
        (b"\x1b[14~", "f4"),
        (b"\x1b[[A", "f1"),
        (b"\x1b[[E", "f5"),
        // the plain keys
        (b"\x7f", "bs"),
        (b"\x08", "bs"),
        (b"\t", "tab"),
        (b"\x1b[Z", "btab"),
        (b"\r", "enter"),
        (b"\x1bOM", "enter"),
        (b" ", "space"),
        // control, alt, and both with a named key
        (b"\x01", "ctrl.a"),
        (b"\x13", "ctrl.s"),
        (b"\x1a", "ctrl.z"),
        (b"\n", "ctrl.j"),
        (b"\x00", "ctrl.space"),
        (b"\x1bx", "alt.x"),
        (b"\x1bX", "alt.X"),
        (b"\x1b\r", "alt.enter"),
        (b"\x1b\x7f", "alt.bs"),
        (b"\x1b\x01", "ctrl.alt.a"),
        (b"\x1b[1;5A", "ctrl.up"),
        (b"\x1b[1;2A", "shift.up"),
        (b"\x1b[1;3C", "alt.right"),
        (b"\x1b[1;6D", "ctrl.shift.left"),
        (b"\x1b[3;5~", "ctrl.del"),
        (b"\x1b[15;2~", "shift.f5"),
        (b"\x1b[1;5P", "ctrl.f1"),
        (b"\x1bO5P", "ctrl.f1"),
        (b"\x1b[13;5u", "ctrl.enter"),
        // typing: ASCII and UTF-8
        (b"q", "q"),
        ("é".as_bytes(), "é"),
        ("日".as_bytes(), "日"),
        ("😀".as_bytes(), "😀"),
    ];
    for (bytes, name) in table {
        assert_eq!(one(bytes), *name, "{bytes:?}");
    }
    assert_eq!(names("é日😀".as_bytes()), ["é", "日", "😀"]);
    assert_eq!(names(b"\x1b\xc3\xa9"), ["alt.é"]);
}

#[test]
fn key_names_round_trip() {
    for n in ["up", "pgdn", "f12", "ctrl.a", "alt.x", "ctrl.alt.up", "shift.f5", "ctrl.space", "esc", "btab", "é", "ctrl.."] {
        let k = Key::from_name(n).unwrap_or_else(|| panic!("{n}"));
        assert_eq!(k.name(), n);
    }
    assert_eq!(Key::from_name("nonsense"), None);
    assert_eq!(Key::from_name("f21"), None);
    assert_eq!(Key::from_name("ctrl."), None);
}

#[test]
fn a_lone_esc_is_told_from_a_sequence_by_the_timeout() {
    let mut d = KeyDecoder::new(50);
    let mut out = Vec::new();
    d.feed(b"\x1b", 100, &mut out);
    assert!(out.is_empty());
    assert_eq!(d.deadline(), Some(150));
    d.tick(149, &mut out);
    assert!(out.is_empty(), "decided too early");
    d.tick(150, &mut out);
    assert_eq!(out.iter().map(|e| e.name()).collect::<Vec<_>>(), ["esc"]);
    assert_eq!(d.deadline(), None);

    // The rest of a sequence arriving inside the timeout makes it a sequence.
    let mut d = KeyDecoder::new(50);
    let mut out = Vec::new();
    d.feed(b"\x1b", 0, &mut out);
    d.feed(b"[", 10, &mut out);
    d.feed(b"1;5", 20, &mut out);
    assert!(out.is_empty());
    d.feed(b"A", 30, &mut out);
    assert_eq!(out.iter().map(|e| e.name()).collect::<Vec<_>>(), ["ctrl.up"]);
    assert_eq!(d.deadline(), None);
    d.tick(10_000, &mut out);
    assert_eq!(out.len(), 1);

    // Esc, a pause past the timeout, then a letter: two keys, not alt.x.
    let mut d = KeyDecoder::new(50);
    let mut out = Vec::new();
    d.feed(b"\x1b", 0, &mut out);
    d.tick(60, &mut out);
    d.feed(b"x", 70, &mut out);
    assert_eq!(out.iter().map(|e| e.name()).collect::<Vec<_>>(), ["esc", "x"]);

    // Esc and a letter read together are alt.x; two Escs are two keys.
    assert_eq!(names(b"\x1bx"), ["alt.x"]);
    assert_eq!(names(b"\x1b\x1b"), ["esc", "esc"]);
    // A sequence that never finishes is Esc and then what was typed.
    assert_eq!(names(b"\x1b[1;"), ["esc", "[", "1", ";"]);
    // The bytes after a complete key are not held back.
    let mut d = KeyDecoder::new(50);
    let mut out = Vec::new();
    d.feed(b"a\x1b", 5, &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(d.deadline(), Some(55));
}

#[test]
fn utf8_typing_and_bad_bytes() {
    // A character split across reads is one key.
    let mut d = KeyDecoder::new(50);
    let mut out = Vec::new();
    d.feed(&"日".as_bytes()[..1], 0, &mut out);
    d.feed(&"日".as_bytes()[1..2], 1, &mut out);
    assert!(out.is_empty());
    d.feed(&"日".as_bytes()[2..], 2, &mut out);
    assert_eq!(out.iter().map(|e| e.name()).collect::<Vec<_>>(), ["日"]);
    // Bad bytes are shown as U+FFFD, never dropped.
    assert_eq!(names(b"a\xffb"), ["a", "\u{FFFD}", "b"]);
    assert_eq!(names(b"\x80"), ["\u{FFFD}"]);
    assert_eq!(names(b"\xe6\x97a"), ["\u{FFFD}", "a"]);
    assert_eq!(names(b"\xe6\x97"), ["\u{FFFD}"]); // cut off, then the timeout passes
    assert_eq!(names(b"\xc0\xaf"), ["\u{FFFD}", "\u{FFFD}"]); // overlong
    assert_eq!(names(b"\xed\xa0\x80"), ["\u{FFFD}", "\u{FFFD}", "\u{FFFD}"]); // surrogate
}

fn mouse(bytes: &[u8]) -> Mouse {
    match decode(bytes).as_slice() {
        [Event::Mouse(m)] => *m,
        other => panic!("{bytes:?}: {other:?}"),
    }
}

#[test]
fn mouse_sgr_press_release_wheel_and_drag() {
    let m = mouse(b"\x1b[<0;10;5M");
    assert_eq!((m.kind, m.button, m.x, m.y, m.mods), (MouseKind::Press, Button::Left, 9, 4, 0));
    let m = mouse(b"\x1b[<0;10;5m");
    assert_eq!((m.kind, m.button, m.x, m.y), (MouseKind::Release, Button::Left, 9, 4));
    let m = mouse(b"\x1b[<2;1;1M");
    assert_eq!((m.kind, m.button, m.x, m.y), (MouseKind::Press, Button::Right, 0, 0));
    let m = mouse(b"\x1b[<1;100;40m");
    assert_eq!((m.kind, m.button, m.x, m.y), (MouseKind::Release, Button::Middle, 99, 39));
    let m = mouse(b"\x1b[<64;3;4M");
    assert_eq!((m.kind, m.button, m.x, m.y), (MouseKind::Press, Button::WheelUp, 2, 3));
    let m = mouse(b"\x1b[<65;3;4M");
    assert_eq!((m.kind, m.button), (MouseKind::Press, Button::WheelDown));
    let m = mouse(b"\x1b[<32;7;8M");
    assert_eq!((m.kind, m.button, m.x, m.y), (MouseKind::Drag, Button::Left, 6, 7));
    let m = mouse(b"\x1b[<35;7;8M");
    assert_eq!((m.kind, m.button), (MouseKind::Move, Button::None));
    let m = mouse(b"\x1b[<20;2;2M"); // left + shift(4) + ctrl(16)
    assert_eq!(m.mods, term::mods::SHIFT | term::mods::CTRL);
    assert_eq!(one(b"\x1b[<0;10;5M"), "mouse");
    // A report split over two reads, and keys around it.
    let mut d = KeyDecoder::new(50);
    let mut out = Vec::new();
    d.feed(b"a\x1b[<0;1", 0, &mut out);
    d.feed(b"0;5Mb", 1, &mut out);
    assert_eq!(out.iter().map(|e| e.name()).collect::<Vec<_>>(), ["a", "mouse", "b"]);
}

#[test]
fn bracketed_paste_arrives_whole() {
    let text = "é 日本 😀\nline two\ttab \u{1b}[A not a key";
    let mut bytes = b"\x1b[200~".to_vec();
    bytes.extend_from_slice(text.as_bytes());
    bytes.extend_from_slice(b"\x1b[201~");
    let ev = decode(&bytes);
    assert_eq!(ev, vec![Event::Paste(text.to_string())]);
    assert_eq!(ev[0].name(), "paste");
    // Split at every byte boundary, including inside the characters and the markers.
    for cut in 1..bytes.len() {
        let mut d = KeyDecoder::new(50);
        let mut out = Vec::new();
        d.feed(&bytes[..cut], 0, &mut out);
        d.feed(&bytes[cut..], 1, &mut out);
        d.tick(5000, &mut out);
        assert_eq!(out, vec![Event::Paste(text.to_string())], "cut at {cut}");
    }
    // One byte at a time.
    let mut d = KeyDecoder::new(50);
    let mut out = Vec::new();
    for (i, b) in bytes.iter().enumerate() {
        d.feed(&[*b], i as u64, &mut out);
    }
    assert_eq!(out, vec![Event::Paste(text.to_string())]);
    assert!(!d.in_paste());
    // Keys before and after; an unfinished paste never times out into keys.
    assert_eq!(names(b"x\x1b[200~ab\x1b[201~y"), ["x", "paste", "y"]);
    let mut d = KeyDecoder::new(50);
    let mut out = Vec::new();
    d.feed(b"\x1b[200~abc", 0, &mut out);
    d.tick(10_000, &mut out);
    assert!(out.is_empty() && d.in_paste());
    d.feed(b"\x1b[201~", 10_001, &mut out);
    assert_eq!(out, vec![Event::Paste("abc".into())]);
    // Invalid UTF-8 inside a paste is shown, not dropped.
    assert_eq!(decode(b"\x1b[200~a\xffb\x1b[201~"), vec![Event::Paste("a\u{FFFD}b".into())]);
    // An empty paste is still one event.
    assert_eq!(decode(b"\x1b[200~\x1b[201~"), vec![Event::Paste(String::new())]);
}

#[test]
fn resize_and_focus_reports() {
    assert_eq!(decode(b"\x1b[48;24;80;0;0t"), vec![Event::Resize { cols: 80, rows: 24 }]);
    assert_eq!(decode(b"\x1b[8;30;100t"), vec![Event::Resize { cols: 100, rows: 30 }]);
    assert_eq!(decode(b"\x1b[I\x1b[O"), vec![Event::Focus(true), Event::Focus(false)]);
    assert_eq!(Event::Resize { cols: 1, rows: 1 }.name(), "resize");
}

#[test]
fn unknown_sequences_are_consumed_without_noise() {
    assert_eq!(names(b"\x1b[99~a"), ["a"]);
    assert_eq!(names(b"\x1b[?1;2cb"), ["b"]);
    assert_eq!(names(b"\x1b[12;40R"), Vec::<String>::new()); // a cursor position reply
}
