// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The bandwidth numbers (terminal design section 0): a typical 80 x 24 form screen, its first
//! draw and the updates after it.  The figures print with `cargo test -p term -- --nocapture`;
//! the asserts hold a budget so a change that makes the diff costlier fails.

mod common;

use common::{assert_same, Emu};
use term::{naive_full_redraw, Buffer, Caps, ColorLevel, Rect, Renderer, Role, Style};

const LABELS: [&str; 6] = ["Name", "Street", "City", "Postcode", "Country", "Phone"];

struct Form {
    values: [String; 6],
    focus: usize,
    status: Option<&'static str>,
}

/// The program's whole screen, drawn from scratch every frame, as a form program would.
fn draw(f: &Form, b: &mut Buffer) {
    b.clear(Style::NORMAL);
    b.fill(Rect::new(0, 0, 80, 1), ' ', Style::new(Role::Bar));
    b.put_str(1, 0, "tfmd  Customers", Style::new(Role::Bar));
    b.put_str(72, 0, "14:05", Style::new(Role::Bar));
    b.frame(Rect::new(1, 2, 78, 17), Style::new(Role::Frame), Some("Customer"));
    for (i, label) in LABELS.iter().enumerate() {
        let y = 4 + 2 * i as i32;
        b.put_str(4, y, &label[..1], Style::new(Role::Hotkey));
        b.put_str(5, y, &label[1..], Style::NORMAL);
        let st = if i == f.focus { Style::new(Role::Focus) } else { Style::NORMAL.underline() };
        b.fill(Rect::new(16, y as usize, 30, 1), ' ', st);
        b.put_str(16, y, &f.values[i], st);
        if i < 2 {
            b.put_str(50, y, "required", Style::new(Role::Readonly));
        }
    }
    b.put_str(16, 17, "[ Save ]", Style::new(Role::Highlight));
    b.put_str(28, 17, "[ Cancel ]", Style::NORMAL);
    if let Some(s) = f.status {
        b.put_str(4, 21, s, Style::new(Role::Success));
    }
    b.fill(Rect::new(0, 23, 80, 1), ' ', Style::new(Role::Bar));
    b.put_str(1, 23, "F1 Help  F2 Save  F3 Find  F10 Menu", Style::new(Role::Bar));
    let col = 16 + text::width::display_width(&f.values[f.focus]);
    b.set_cursor(Some((col, 4 + 2 * f.focus)));
}

fn new_form() -> Form {
    Form {
        values: [String::new(), "12 Elm Street".into(), "Springfield".into(), "62704".into(), "United States".into(), "555 0100".into()],
        focus: 0,
        status: None,
    }
}

/// Render one frame into the emulated terminal and check it matches; returns the bytes.
fn frame(r: &mut Renderer, emu: &mut Emu, b: &Buffer, level: ColorLevel, ctx: &str) -> usize {
    let mut out = Vec::new();
    let fr = r.render(b, &mut out);
    emu.feed(&out);
    assert_same(emu, b, r.theme(), level, ctx);
    fr.bytes
}

#[test]
fn a_form_screen_costs_few_bytes() {
    println!();
    println!("{:<10} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}", "colour", "first", "naive", "key 'D'", "15 keys", "tab", "status", "no change");
    for level in [ColorLevel::Mono, ColorLevel::Ansi8, ColorLevel::Ansi256, ColorLevel::TrueColor] {
        let mut r = Renderer::new(Caps { color: level, erase_line: true, sync: false });
        let mut emu = Emu::new(80, 24);
        let mut b = Buffer::new(80, 24);
        let mut f = new_form();
        draw(&f, &mut b);
        let naive = naive_full_redraw(&b, r.theme(), level).len();
        let first = frame(&mut r, &mut emu, &b, level, "first");

        // One keystroke.
        f.values[0].push('D');
        draw(&f, &mut b);
        let key1 = frame(&mut r, &mut emu, &b, level, "one key");

        // The rest of a name, one key a frame.
        let mut keys = key1;
        for c in "onald Montaine".chars() {
            f.values[0].push(c);
            draw(&f, &mut b);
            keys += frame(&mut r, &mut emu, &b, level, "typing");
        }
        assert_eq!(f.values[0], "Donald Montaine");

        // Tab to the next field: two fields change their look, the cursor moves.
        f.focus = 1;
        draw(&f, &mut b);
        let tab = frame(&mut r, &mut emu, &b, level, "tab");

        // A status message appears.
        f.status = Some("Saved.");
        draw(&f, &mut b);
        let status = frame(&mut r, &mut emu, &b, level, "status");

        // Redrawing a screen that did not change costs nothing.
        draw(&f, &mut b);
        let same = frame(&mut r, &mut emu, &b, level, "same");

        println!("{:<10} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}", format!("{level:?}"), first, naive, key1, keys, tab, status, same);

        assert!(first < naive, "{level:?}: the first draw must beat a naive redraw");
        assert!(first < 2500, "{level:?}: first draw {first} bytes");
        assert!(key1 < 60, "{level:?}: one key {key1} bytes");
        assert!(keys < 120, "{level:?}: fifteen keys {keys} bytes");
        assert!(tab < 300, "{level:?}: tab {tab} bytes");
        assert!(status < 80, "{level:?}: status {status} bytes");
        assert_eq!(same, 0);
        assert_eq!(r.frames(), 19);
    }
}

#[test]
fn a_one_field_update_is_a_few_dozen_bytes() {
    // The measure the design holds: one field changes in a screen already shown.
    let level = ColorLevel::Ansi256;
    let mut r = Renderer::new(Caps { color: level, erase_line: true, sync: false });
    let mut emu = Emu::new(80, 24);
    let mut b = Buffer::new(80, 24);
    let mut f = new_form();
    draw(&f, &mut b);
    let first = frame(&mut r, &mut emu, &b, level, "first");
    f.values[2] = "Shelbyville".into();
    draw(&f, &mut b);
    let mut out = Vec::new();
    let fr = r.render(&b, &mut out);
    emu.feed(&out);
    assert_same(&emu, &b, r.theme(), level, "city");
    println!("first draw {first} bytes; City field 'Springfield' -> 'Shelbyville': {} bytes, {} cells, {} moves: {:?}", fr.bytes, fr.cells, fr.moves, String::from_utf8_lossy(&out));
    assert!(fr.bytes < 60);
    assert!(fr.bytes * 20 < first);
}
