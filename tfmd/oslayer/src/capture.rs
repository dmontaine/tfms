// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The command-line subcommands print with `outln!` / `errln!` and read their standard input with
//! `read_line`. In the `tfmd` program these are the process's own streams. When the running server
//! carries out an administration command for a client (server design, local administration), it
//! runs the subcommand on a worker thread with a capture installed: the output goes to buffers
//! that become the answer, the input is what the client sent, and `actor()` names who is acting.
//! The capture belongs to the thread, so the server's own logging is never mixed into it.

use std::cell::RefCell;
use std::io::Write;

struct Capture {
    out: Vec<u8>,
    err: Vec<u8>,
    input: Vec<u8>,
    at: usize,
    actor: String,
}

thread_local! {
    static CAP: RefCell<Option<Capture>> = const { RefCell::new(None) };
}

/// Starts capturing on this thread. `actor` is the name audit entries carry for what is done.
pub fn begin(input: Vec<u8>, actor: &str) {
    CAP.with(|c| *c.borrow_mut() = Some(Capture { out: Vec::new(), err: Vec::new(), input, at: 0, actor: actor.to_string() }));
}

/// Ends the capture; returns what was printed to standard output and to standard error.
pub fn end() -> (Vec<u8>, Vec<u8>) {
    CAP.with(|c| c.borrow_mut().take()).map(|c| (c.out, c.err)).unwrap_or_default()
}

/// True while this thread captures.
pub fn active() -> bool {
    CAP.with(|c| c.borrow().is_some())
}

/// Who acts: the captured actor, else `default`.
pub fn actor(default: &str) -> String {
    CAP.with(|c| c.borrow().as_ref().map(|c| c.actor.clone())).unwrap_or_else(|| default.to_string())
}

#[doc(hidden)]
pub fn write_out(args: std::fmt::Arguments) {
    let done = CAP.with(|c| match c.borrow_mut().as_mut() {
        Some(c) => {
            let _ = c.out.write_fmt(args);
            true
        }
        None => false,
    });
    if !done {
        let mut so = std::io::stdout().lock();
        let _ = so.write_fmt(args);
    }
}

#[doc(hidden)]
pub fn write_err(args: std::fmt::Arguments) {
    let done = CAP.with(|c| match c.borrow_mut().as_mut() {
        Some(c) => {
            let _ = c.err.write_fmt(args);
            true
        }
        None => false,
    });
    if !done {
        let mut se = std::io::stderr().lock();
        let _ = se.write_fmt(args);
    }
}

/// Raw bytes to standard output (or the capture).
pub fn write_out_bytes(b: &[u8]) {
    let done = CAP.with(|c| c.borrow_mut().as_mut().map(|c| c.out.extend_from_slice(b)).is_some());
    if !done {
        let _ = std::io::stdout().lock().write_all(b);
    }
}

/// Raw bytes to standard error (or the capture).
pub fn write_err_bytes(b: &[u8]) {
    let done = CAP.with(|c| c.borrow_mut().as_mut().map(|c| c.err.extend_from_slice(b)).is_some());
    if !done {
        let _ = std::io::stderr().lock().write_all(b);
    }
}

/// Reads one line (with its newline) of standard input, or of what the client sent.
pub fn read_line(buf: &mut String) -> std::io::Result<usize> {
    let from_capture = CAP.with(|c| {
        c.borrow_mut().as_mut().map(|c| {
            let rest = &c.input[c.at..];
            let n = rest.iter().position(|b| *b == b'\n').map(|i| i + 1).unwrap_or(rest.len());
            buf.push_str(&String::from_utf8_lossy(&rest[..n]));
            c.at += n;
            n
        })
    });
    match from_capture {
        Some(n) => Ok(n),
        None => std::io::BufRead::read_line(&mut std::io::stdin().lock(), buf),
    }
}

/// `print!` that follows the capture.
#[macro_export]
macro_rules! out {
    ($($a:tt)*) => { $crate::capture::write_out(format_args!($($a)*)) };
}

/// `println!` that follows the capture.
#[macro_export]
macro_rules! outln {
    () => { $crate::capture::write_out(format_args!("\n")) };
    ($($a:tt)*) => { $crate::capture::write_out(format_args!("{}\n", format_args!($($a)*))) };
}

/// `eprint!` that follows the capture.
#[macro_export]
macro_rules! err {
    ($($a:tt)*) => { $crate::capture::write_err(format_args!($($a)*)) };
}

/// `eprintln!` that follows the capture.
#[macro_export]
macro_rules! errln {
    () => { $crate::capture::write_err(format_args!("\n")) };
    ($($a:tt)*) => { $crate::capture::write_err(format_args!("{}\n", format_args!($($a)*))) };
}
