<!--
tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
-->

# term - the terminal core

Stage 1 of the terminal interface (`cleanroom/shared/terminal-design.md`, sections 3a and 4).
A pure library: no terminal I/O, no global state, no clock of its own.  The caller reads and
writes the bytes and passes the time.

| Module | What it does |
|---|---|
| `buffer` | `Buffer`: a grid of `Cell`s (one grapheme cluster and a `Style` each).  Wide characters take two cells, combining marks none (widths from `text::width`).  Clip regions (`push_clip` / `pop_clip`), save-under (`save` / `restore`), `put_str`, `fill`, `frame`.  Control characters (C0, DEL, C1) are shown as placeholders and never stored. |
| `render` | `Renderer`: a shadow of the terminal and `render(&Buffer, &mut Vec<u8>) -> Frame` that appends the fewest ANSI / VT bytes to make the terminal match.  `Frame` is the bandwidth counter.  The only module that writes escape sequences. |
| `style` | `Role` (normal, highlight, bar, hotkey, frame, disabled, error, warning, success, readonly, busy, focus), `Style`, `Theme`, `ColorLevel` (mono, 8, 256, true colour). |
| `keys` | `KeyDecoder`: bytes and a clock to `Event`s: named keys (`up`, `f5`, `ctrl.a`, `alt.x`, `ctrl.up`), mouse (SGR 1006), one `Paste` per bracketed paste, `Resize`, `Focus`.  Full UTF-8; bad bytes show as U+FFFD. |

```rust
use term::*;

let mut buf = Buffer::new(80, 24);
buf.put_str(2, 1, "Name: ", Style::NORMAL);
buf.put_str(8, 1, "Zoë 日本", Style::new(Role::Highlight));
buf.set_cursor(Some((8, 1)));

let mut renderer = Renderer::new(Caps::default());
let mut out = Vec::new();
renderer.enter(&Setup::default(), &mut out);   // alt screen, no auto-wrap, paste, mouse
let frame = renderer.render(&buf, &mut out);   // first call: clear and full draw
// write `out` to the terminal; frame.bytes is what that frame cost
out.clear();
let frame = renderer.render(&buf, &mut out);   // nothing changed: out stays empty

let mut keys = KeyDecoder::new(50);            // a lone Esc is decided after 50 ms
let mut events = Vec::new();
keys.feed(b"\x1b[1;5A", now_ms, &mut events);  // -> ctrl.up
keys.tick(now_ms, &mut events);                // call when keys.deadline() has passed
```

## Drawing by difference

Per row, left to right: a cell is changed if its text, width or resolved look differs from the
shadow.  A run starts at a changed cell and the cursor goes there by the shortest of `CUP`,
`CHA`, `CUF`/`CUB`/`CUU`/`CUD`, `CR`, `BS`.  SGR is emitted as the shorter of an incremental
change or a reset plus the full set.  Unchanged cells between two changes are written through
when that costs no more bytes than a move.  A changed tail of identical blanks is cleared with
`EL`.  A full clear and redraw happens on the first frame, a new size, a new theme or caps, and
`request_full()`.  Run `cargo test -p term -- --nocapture` to see the byte counts of a 80 x 24
form screen.

## Notes

- `enter` turns auto-wrap off; the renderer relies on it (it never writes past the last column
  and does not track the cursor after it).
- `EL` assumes the terminal erases with the current background (xterm family, WezTerm); set
  `Caps::erase_line = false` for one that does not.
- Zero-width characters other than C0 / C1 (joiners, bidi controls) are kept in their cell; a
  lone one with no base before it sits on a dotted circle.
- Sequences the key decoder does not know are consumed and give no event.
