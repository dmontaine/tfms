// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

use term::{Buffer, Rect, Role, Style};

const N: Style = Style::NORMAL;

fn same_cells(a: &Buffer, b: &Buffer) {
    assert_eq!((a.width(), a.height()), (b.width(), b.height()));
    for y in 0..a.height() {
        for x in 0..a.width() {
            assert_eq!(a.cell(x, y), b.cell(x, y), "cell ({x},{y})");
        }
    }
}

#[test]
fn combining_marks_stay_in_one_cell() {
    let mut b = Buffer::new(10, 1);
    let end = b.put_str(0, 0, "e\u{301}x\u{0308}\u{0323}y", N);
    assert_eq!(end, 3);
    assert_eq!(b.cell(0, 0).unwrap().text(), "e\u{301}");
    assert_eq!(b.cell(0, 0).unwrap().width(), 1);
    assert_eq!(b.cell(1, 0).unwrap().text(), "x\u{0308}\u{0323}");
    assert_eq!(b.cell(2, 0).unwrap().text(), "y");
    assert!(b.cell(3, 0).unwrap().is_blank());
}

#[test]
fn a_lone_mark_joins_the_cell_before_or_sits_on_a_circle() {
    let mut b = Buffer::new(6, 1);
    b.put_str(0, 0, "\u{301}a", N);
    assert_eq!(b.cell(0, 0).unwrap().text(), "\u{25CC}\u{301}");
    assert_eq!(b.cell(1, 0).unwrap().text(), "a");
}

#[test]
fn wide_characters_take_two_cells() {
    let mut b = Buffer::new(10, 1);
    let end = b.put_str(0, 0, "日本a", N);
    assert_eq!(end, 5);
    assert_eq!((b.cell(0, 0).unwrap().text(), b.cell(0, 0).unwrap().width()), ("日", 2));
    assert!(b.cell(1, 0).unwrap().is_continuation());
    assert_eq!((b.cell(2, 0).unwrap().text(), b.cell(2, 0).unwrap().width()), ("本", 2));
    assert!(b.cell(3, 0).unwrap().is_continuation());
    assert_eq!(b.cell(4, 0).unwrap().text(), "a");
    assert_eq!(b.row_text(0), "日本a     ");
    // An emoji, a flag and a ZWJ family are one wide cluster each.
    let mut b = Buffer::new(12, 1);
    let end = b.put_str(0, 0, "😀🇯🇵👨\u{200D}👩\u{200D}👧x", N);
    assert_eq!(end, 7);
    assert_eq!(b.cell(0, 0).unwrap().text(), "😀");
    assert_eq!(b.cell(2, 0).unwrap().text(), "🇯🇵");
    assert_eq!(b.cell(4, 0).unwrap().text(), "👨\u{200D}👩\u{200D}👧");
    assert_eq!(b.cell(6, 0).unwrap().text(), "x");
}

#[test]
fn a_write_cutting_a_wide_character_pads_with_spaces() {
    // A narrow write over the right half: the left half becomes a space.
    let mut b = Buffer::new(8, 1);
    b.put_str(0, 0, "日本", N);
    b.put_str(1, 0, "x", N);
    assert_eq!(b.row_text(0), " x本    ");
    // A narrow write over the left half: the right half becomes a space.
    let mut b = Buffer::new(8, 1);
    b.put_str(0, 0, "日本", N);
    b.put_str(0, 0, "x", N);
    assert_eq!(b.row_text(0), "x 本    ");
    assert!(b.cell(1, 0).unwrap().is_blank());
    // A wide write over the halves of two: both neighbours are padded.
    let mut b = Buffer::new(8, 1);
    b.put_str(0, 0, "日本", N);
    b.put_str(1, 0, "語", N);
    assert_eq!(b.row_text(0), " 語     ");
    assert!(b.cell(0, 0).unwrap().is_blank() && b.cell(3, 0).unwrap().is_blank());
    // A wide character that does not fit in the clip: a space where its half would show.
    let mut b = Buffer::new(8, 1);
    b.push_clip(Rect::new(0, 0, 3, 1));
    b.put_str(0, 0, "日本日", N);
    assert_eq!(b.row_text(0), "日      ");
    assert_eq!(b.cell(0, 0).unwrap().text(), "日");
    assert!(b.cell(2, 0).unwrap().is_blank());
    assert!(b.cell(3, 0).unwrap().is_blank());
    // Cut on the left by the clip: the half that shows is a space of the written style.
    let mut b = Buffer::new(8, 1);
    b.push_clip(Rect::new(1, 0, 6, 1));
    b.put_str(0, 0, "日a", Style::new(Role::Error));
    assert!(b.cell(0, 0).unwrap().is_blank() && b.cell(0, 0).unwrap().style() == N);
    assert!(b.cell(1, 0).unwrap().is_blank() && b.cell(1, 0).unwrap().style() == Style::new(Role::Error));
    assert_eq!(b.cell(2, 0).unwrap().text(), "a");
    // Negative start.
    let mut b = Buffer::new(8, 1);
    b.put_str(-1, 0, "日a", N);
    assert_eq!(b.row_text(0), " a      ");
}

#[test]
fn the_width_comes_from_the_text_crate() {
    let mut b = Buffer::new(40, 1);
    for s in ["abc", "日本語", "e\u{301}", "😀", "한글", "ｱｲｳ", "Ａ", "👍🏽", "a\u{200D}b"] {
        let end = b.put_str(0, 0, s, N);
        assert_eq!(end as usize, text::width::display_width(s), "{s:?}");
    }
}

#[test]
fn control_characters_are_shown_never_stored() {
    let mut b = Buffer::new(30, 1);
    let end = b.put_str(0, 0, "a\x1b[31mb\x07\r\n\x7f\u{85}\u{9b}z", N);
    assert_eq!(end, 14);
    let t = b.row_text(0);
    assert!(t.starts_with("a\u{241B}[31mb\u{2407}\u{240D}\u{240A}\u{2421}\u{FFFD}\u{FFFD}z"), "{t:?}");
    for x in 0..30 {
        for c in b.cell(x, 0).unwrap().text().chars() {
            let n = c as u32;
            assert!(n >= 0x20 && !(0x7F..=0x9F).contains(&n), "control char {n:#x} stored");
        }
    }
}

#[test]
fn clipping_confines_every_write() {
    let mut b = Buffer::new(10, 4);
    b.push_clip(Rect::new(2, 1, 4, 2));
    b.put_str(0, 0, "zzzzzzzzzz", N);
    b.put_str(0, 1, "abcdefghij", N);
    b.put_str(-5, 2, "0123456789", N);
    b.put_str(0, 3, "zzzzzzzzzz", N);
    b.fill(Rect::new(0, 0, 10, 4), '#', Style::new(Role::Frame));
    b.pop_clip();
    assert_eq!(b.row_text(0), "          ");
    assert_eq!(b.row_text(1), "  ####    ");
    assert_eq!(b.row_text(2), "  ####    ");
    assert_eq!(b.row_text(3), "          ");
    // Nested clips intersect and unwind.
    b.push_clip(Rect::new(0, 0, 5, 5));
    b.push_clip(Rect::new(3, 0, 5, 5));
    assert_eq!(b.clip(), Rect::new(3, 0, 2, 4));
    b.pop_clip();
    assert_eq!(b.clip(), Rect::new(0, 0, 5, 4));
    b.pop_clip();
    assert_eq!(b.clip(), Rect::new(0, 0, 10, 4));
}

fn background() -> Buffer {
    let mut b = Buffer::new(24, 6);
    for y in 0..6 {
        let line = if y % 2 == 0 { "日本語のテキスト abcdefg" } else { "ab日cd本ef語gh e\u{301}e\u{301}x" };
        b.put_str(0, y, line, Style::new(Role::Frame));
    }
    b.set_cursor(Some((3, 3)));
    b
}

#[test]
fn save_under_restores_exactly() {
    for (x, y, w, h) in [(3, 1, 9, 4), (1, 0, 5, 6), (2, 2, 8, 2), (0, 0, 24, 6), (5, 1, 7, 3), (11, 2, 12, 3)] {
        let mut b = background();
        let before = b.clone();
        let r = Rect::new(x, y, w, h);
        let saved = b.save(r);
        let sr = saved.rect();
        assert!(sr.x <= r.x && sr.right() >= r.right() && sr.y == r.y && sr.h == r.h);
        // The pop-up: clipped to its rectangle, filled, framed, with wide text inside and a
        // wide character that is cut at the edge.
        b.push_clip(r);
        b.fill(r, ' ', Style::new(Role::Bar));
        b.frame(r, Style::new(Role::Frame), Some("Pop"));
        b.put_str(r.x as i32 + 1, r.y as i32 + 1, "日本語日本語日本語", Style::new(Role::Highlight));
        b.put_str(r.x as i32 - 1, r.y as i32, "日日日日日日日日日日日日", Style::new(Role::Error));
        b.pop_clip();
        assert_ne!(b.row_text(r.y), before.row_text(r.y));
        b.restore(&saved);
        same_cells(&b, &before);
    }
}

#[test]
fn save_under_widens_over_a_cut_wide_character() {
    let mut b = Buffer::new(8, 1);
    b.put_str(0, 0, "日本語x", N);
    // Columns 1..5 cut 日 on the left and 語 (4,5) on the right.
    let s = b.save(Rect::new(1, 0, 4, 1));
    assert_eq!(s.rect(), Rect::new(0, 0, 6, 1));
}

#[test]
fn resize_keeps_what_fits() {
    let mut b = Buffer::new(6, 2);
    b.put_str(0, 0, "ab日cd", N);
    b.set_cursor(Some((5, 1)));
    b.resize(3, 1);
    assert_eq!(b.row_text(0), "ab ");
    assert_eq!(b.cursor(), None);
    b.resize(5, 2);
    assert_eq!(b.row_text(0), "ab   ");
    assert_eq!(b.row_text(1), "     ");
}

#[test]
fn frame_draws_a_box_with_a_title() {
    let mut b = Buffer::new(12, 4);
    b.frame(Rect::new(1, 0, 10, 4), N, Some("Hi"));
    let bar = "\u{2500}";
    assert_eq!(b.row_text(0), format!(" \u{250C}{bar} Hi {}\u{2510} ", bar.repeat(3)));
    assert_eq!(b.row_text(1), format!(" \u{2502}{}\u{2502} ", " ".repeat(8)));
    assert_eq!(b.row_text(3), format!(" \u{2514}{}\u{2518} ", bar.repeat(8)));
}
