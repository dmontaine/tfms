// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Reading a typed recovery key (backups stage 5 as changed by `recovery-k2-names.md` K22): from a pipe one line, at a terminal one
//! group at a time, VISIBLE as it is typed (a long key nobody can see is almost impossible to type right), on the terminal's alternate
//! screen that is cleared on acceptance and on abort.  Always unbuffered into one fixed 257-byte buffer that is wiped after use.  What
//! comes back says WHAT is wrong, never a character typed.

use crate::recovery::{self, FormError, Reason, Secret};
use oslayer::secret::{self, Screen, Secret as Line};
use std::io::Write;

/// The longest line read as a recovery key (the limits registry's `backup.recovery_key_input`).
pub const INPUT_BYTES: usize = limits::RECOVERY_KEY_INPUT_BYTES as usize;

/// What was read: the secret, or why not (the reason, and the sentence to show).
pub enum Got {
    Key(Secret),
    Bad(FormError, String),
}

fn bad(reason: Reason, text: &str) -> Got {
    Got::Bad(FormError { reason, group: None }, text.to_string())
}

fn prompt(text: &str) {
    let mut e = std::io::stderr();
    let _ = e.write_all(text.as_bytes());
    let _ = e.flush();
}

/// One line, visible; None at the end of the input.
fn ask(buf: &mut [u8; INPUT_BYTES + 1]) -> Option<usize> {
    loop {
        match secret::read_visible_line(buf, INPUT_BYTES) {
            Line::Line(n) => return Some(n),
            Line::End => return None,
            Line::TooLong => prompt("that is too long: type it again\n"),
        }
    }
}

/// At a terminal: Group 1 of 5 ... Group 5 of 5, each shown as it is typed and checked for FORM when entered (five characters of the
/// alphabet); the arithmetic check runs when group 5 is in, names the group that does not check and asks only that one again.  Two mistakes
/// or a swap ask for all five.  The alternate screen is cleared when it is done, however it ends.
fn terminal_entry() -> Got {
    let mut screen = Screen::enter();
    prompt("Type the recovery key from the paper, one group of five characters at a time.\nWhat you type is shown, so you can check it against the paper. I, L, O and U are not used in it.\n");
    let mut buf = [0u8; INPUT_BYTES + 1];
    // a run that derives never pins its future memory, so the typed buffer is kept off the swap by itself
    secret::lock(&buf);
    let mut parts: Vec<Vec<u8>> = Vec::new();
    let result = (|| -> Option<Got> {
        // one group, asked until its form is right
        let group = |g: usize, buf: &mut [u8; INPUT_BYTES + 1]| -> Option<Vec<u8>> {
            loop {
                prompt(&format!("Group {} of 5: ", g));
                let n = ask(buf)?;
                match recovery::clean_part(&buf[..n]) {
                    Some(p) if recovery::group_form_ok(&p) => return Some(p),
                    _ => prompt(&format!("group {} is 5 characters, 0-9 and A-Z but not I, L, O or U: type it again\n", g)),
                }
            }
        };
        for g in 1..=5 {
            parts.push(group(g, &mut buf)?);
        }
        loop {
            let mut line: Vec<u8> = parts.iter().flat_map(|p| p.iter().copied()).collect();
            let r = recovery::decode(&line);
            crypto::wipe(&mut line);
            match r {
                Ok(s) => return Some(Got::Key(s)),
                Err(FormError { reason: Reason::Group, group: Some(g) }) => {
                    prompt(&format!("group {} of 5 does not check: look at the paper and type that group again\n", g));
                    let p = group(g as usize, &mut buf)?;
                    crypto::wipe(&mut parts[g as usize - 1]);
                    parts[g as usize - 1] = p;
                }
                Err(_) => {
                    prompt("the key does not check as a whole (two mistakes, or two characters swapped): type all five groups again\n");
                    for p in parts.iter_mut() {
                        crypto::wipe(p);
                    }
                    parts.clear();
                    for g in 1..=5 {
                        parts.push(group(g, &mut buf)?);
                    }
                }
            }
        }
    })();
    crypto::wipe(&mut buf);
    for p in parts.iter_mut() {
        crypto::wipe(p);
    }
    // acceptance or abort: the screen is cleared and left
    screen.leave();
    result.unwrap_or_else(|| bad(Reason::Form, "no recovery key was typed: the input ended"))
}

/// The secret from standard input: one line (the first that is not blank, at most 256 bytes), or at a terminal group by group.
pub fn read_key() -> Got {
    if oslayer::is_terminal(0) {
        return terminal_entry();
    }
    let mut buf = [0u8; INPUT_BYTES + 1];
    secret::lock(&buf);
    let got = match secret::read_secret_line(&mut buf, INPUT_BYTES) {
        Line::End => bad(Reason::Form, "no recovery key was given on standard input"),
        Line::TooLong => bad(Reason::Form, "that line is too long to be a recovery key (the key is one line of 37 characters; copy that line only)"),
        Line::Line(n) => match recovery::decode(&buf[..n]) {
            Ok(t) => Got::Key(t),
            Err(e) => Got::Bad(e, e.message()),
        },
    };
    crypto::wipe(&mut buf);
    got
}
