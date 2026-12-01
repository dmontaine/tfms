// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! What a command that holds a key needs of the operating system (backups stage 5, `backup-stage5-names.md` rows 79-80):
//! the process hardening (no core dump, no ptrace-readable memory, memory kept off the swap when it can be, a panic hook
//! whose text never holds a value), and reading a typed secret UNBUFFERED into a buffer the caller owns and wipes - never
//! through `BufRead`, which would leave a copy of the key in a buffer nothing wipes - with the terminal's echo off when
//! the input is a terminal.

use std::io::Read;
use std::mem::ManuallyDrop;
use std::os::unix::io::FromRawFd;

extern "C" {
    fn prctl(option: i32, ...) -> i32;
    fn setrlimit(resource: i32, rlim: *const Rlimit) -> i32;
    fn mlockall(flags: i32) -> i32;
    fn mlock(addr: *const std::os::raw::c_void, len: usize) -> i32;
    fn tcgetattr(fd: i32, t: *mut Termios) -> i32;
    fn tcsetattr(fd: i32, optional_actions: i32, t: *const Termios) -> i32;
}

const PR_SET_DUMPABLE: i32 = 4;
const RLIMIT_CORE: i32 = 4;
const MCL_CURRENT: i32 = 1;
const MCL_FUTURE: i32 = 2;
const ECHO: u32 = 0o10;
/// Changes take effect now and what was typed ahead is kept (`TCSAFLUSH` would throw a pasted key away).
const TCSANOW: i32 = 0;

#[repr(C)]
struct Rlimit {
    cur: u64,
    max: u64,
}

/// glibc's and musl's `struct termios` on Linux (x86-64 and aarch64): four flag words, the line discipline, 32 control
/// characters, two speeds.
#[repr(C)]
#[derive(Clone, Copy)]
struct Termios {
    iflag: u32,
    oflag: u32,
    cflag: u32,
    lflag: u32,
    line: u8,
    cc: [u8; 32],
    ispeed: u32,
    ospeed: u32,
}

/// The text a panic prints in a command that holds a key: fixed, so no value can be in it.
pub const PANIC_TEXT: &str = "tfmd: the command stopped on an internal error. Nothing of a key is shown here; run it again, and report this with the command's name only.";

/// Hardens this process before it reads or holds a key: it may not be dumped (`PR_SET_DUMPABLE` 0: no core file, no
/// reading its memory with `ptrace` or `/proc/PID/mem` by the same user), a core file is of size 0, its memory is locked off
/// the swap when the system lets it (a failure is not fatal and is not reported: it says nothing of the key), and a panic
/// prints one fixed sentence.
pub fn harden() {
    harden_with(true);
}

/// As `harden`, for a run that DERIVES a key from a passphrase (backups stage 6, row 118): never `mlockall(MCL_FUTURE)`, which would
/// make the 256 MiB allocation of Argon2id fail for a user and pin it under root; `MCL_CURRENT` at most, and the caller `lock`s its
/// fixed buffers one by one.
pub fn harden_for_derivation() {
    harden_with(false);
}

/// Asks the system to keep this buffer off the swap (`mlock`); a failure is not fatal and is not reported.
pub fn lock(buf: &[u8]) {
    // SAFETY: `mlock` is given a pointer and a length of memory the caller owns; it only pins pages.
    unsafe {
        mlock(buf.as_ptr() as *const std::os::raw::c_void, buf.len());
    }
}

fn harden_with(future: bool) {
    // SAFETY: `prctl` with PR_SET_DUMPABLE takes one integer; `setrlimit` is given a pointer to a structure that lives for
    // the call; `mlockall` takes flags.  None of them touches memory the program owns.
    unsafe {
        prctl(PR_SET_DUMPABLE, 0);
        let none = Rlimit { cur: 0, max: 0 };
        setrlimit(RLIMIT_CORE, &none);
        mlockall(if future { MCL_CURRENT | MCL_FUTURE } else { MCL_CURRENT });
    }
    #[cfg(not(test))]
    std::panic::set_hook(Box::new(|_| {
        let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("{}\n", PANIC_TEXT).as_bytes());
    }));
}

/// How reading a secret line ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Secret {
    /// A line of this many bytes is in the buffer (no line end, leading blank lines skipped).
    Line(usize),
    /// More than the limit: the rest of the line was left unread.
    TooLong,
    /// The input ended before a line with anything on it.
    End,
}

/// Turns the echo of the terminal on standard input off for as long as it lives (when standard input is a terminal).
pub struct NoEcho {
    saved: Option<Termios>,
}

impl NoEcho {
    pub fn new() -> NoEcho {
        let mut t = Termios { iflag: 0, oflag: 0, cflag: 0, lflag: 0, line: 0, cc: [0; 32], ispeed: 0, ospeed: 0 };
        // SAFETY: `tcgetattr` fills the structure it is given a pointer to; `tcsetattr` reads one; both live for the calls.
        unsafe {
            if crate::is_terminal(0) && tcgetattr(0, &mut t) == 0 {
                let saved = t;
                t.lflag &= !ECHO;
                tcsetattr(0, TCSANOW, &t);
                return NoEcho { saved: Some(saved) };
            }
        }
        NoEcho { saved: None }
    }
}

impl Default for NoEcho {
    fn default() -> NoEcho {
        NoEcho::new()
    }
}

impl Drop for NoEcho {
    fn drop(&mut self) {
        if let Some(t) = &self.saved {
            // SAFETY: as in `new`.
            unsafe {
                tcsetattr(0, TCSANOW, t);
            }
        }
    }
}

/// Reads one line of at most `max` bytes from standard input into `buf` (`buf.len() > max`), one byte per `read`, with no
/// buffer of this program's between the file and `buf`; a terminal's echo is off meanwhile.  Blank lines and white space
/// before the line are skipped; the line ends at a newline (a final `\r` is dropped) or at the end of the input.
pub fn read_secret_line(buf: &mut [u8], max: usize) -> Secret {
    // SAFETY: descriptor 0 is the process's own standard input; `ManuallyDrop` keeps it from being closed.
    let mut stdin = ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(0) });
    let echo_off = NoEcho::new();
    let on_terminal = echo_off.saved.is_some();
    let result = read_secret_from(&mut *stdin, buf, max);
    drop(echo_off);
    if on_terminal {
        // the person's Enter was not echoed: end their line on the screen
        let _ = std::io::Write::write_all(&mut std::io::stderr(), b"\n");
    }
    result
}

/// Reads one VISIBLE line (recovery-k2-names.md K22): as `read_secret_line` but the terminal's echo is left as it is, so the person sees
/// what they type and can check it against the paper.  The caller wipes `buf`.
pub fn read_visible_line(buf: &mut [u8], max: usize) -> Secret {
    // SAFETY: descriptor 0 is the process's own standard input; `ManuallyDrop` keeps it from being closed.
    let mut stdin = ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(0) });
    read_secret_from(&mut *stdin, buf, max)
}

extern "C" {
    fn signal(signum: i32, handler: usize) -> usize;
    fn write(fd: i32, buf: *const std::os::raw::c_void, n: usize) -> isize;
    fn _exit(code: i32) -> !;
}

const SIGHUP: i32 = 1;
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;
/// What enters the terminal's ALTERNATE screen (nothing typed or shown there reaches the scrollback) and clears it.
pub const SCREEN_ENTER: &str = "\x1b[?1049h\x1b[H\x1b[2J";
/// What clears the screen and leaves the alternate one.
pub const SCREEN_LEAVE: &str = "\x1b[2J\x1b[3J\x1b[H\x1b[?1049l";

extern "C" fn on_abort(sig: i32) {
    // SAFETY: only async-signal-safe calls: `write` of a constant and `_exit`.
    unsafe {
        write(2, SCREEN_LEAVE.as_ptr() as *const std::os::raw::c_void, SCREEN_LEAVE.len());
        _exit(128 + sig);
    }
}

/// The alternate screen a typed recovery key is entered on (K22): entered when standard input and standard error are terminals, cleared
/// and left when it is dropped, on acceptance, on an error and on abort - an interrupt (Ctrl-C), a hang-up or a termination clears the
/// screen at once and ends the run.  Where there is no terminal it does nothing.
pub struct Screen {
    on: bool,
}

impl Screen {
    pub fn enter() -> Screen {
        let on = crate::is_terminal(0) && crate::is_terminal(2);
        if on {
            let mut e = std::io::stderr();
            let _ = std::io::Write::write_all(&mut e, SCREEN_ENTER.as_bytes());
            let _ = std::io::Write::flush(&mut e);
            // SAFETY: `on_abort` is an `extern "C"` function that does nothing but `write` and `_exit`; `signal` only installs it.
            unsafe {
                signal(SIGINT, on_abort as *const () as usize);
                signal(SIGHUP, on_abort as *const () as usize);
                signal(SIGTERM, on_abort as *const () as usize);
            }
        }
        Screen { on }
    }

    /// True when the alternate screen is in use.
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Clears the screen and leaves it (also done when dropped); the signals go back to their default.
    pub fn leave(&mut self) {
        if self.on {
            self.on = false;
            // SAFETY: the default action (0 = SIG_DFL) is put back.
            unsafe {
                signal(SIGINT, 0);
                signal(SIGHUP, 0);
                signal(SIGTERM, 0);
            }
            let mut e = std::io::stderr();
            let _ = std::io::Write::write_all(&mut e, SCREEN_LEAVE.as_bytes());
            let _ = std::io::Write::flush(&mut e);
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.leave();
    }
}

/// One PASSPHRASE line (backups stage 6, rows 4-8): the bytes before the first LF with that LF removed and nothing else trimmed (a
/// passphrase may begin or end with a space, and a CR is a byte the caller refuses), one byte per `read`, the echo off at a terminal.
/// `End` only when the input ended with no byte at all; a line of more than `max` bytes is `TooLong` and the rest is not read.
pub fn read_passphrase_line(buf: &mut [u8], max: usize) -> Secret {
    // SAFETY: descriptor 0 is the process's own standard input; `ManuallyDrop` keeps it from being closed.
    let mut stdin = ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(0) });
    let echo_off = NoEcho::new();
    let on_terminal = echo_off.saved.is_some();
    let result = read_passphrase_from(&mut *stdin, buf, max);
    drop(echo_off);
    if on_terminal {
        let _ = std::io::Write::write_all(&mut std::io::stderr(), b"\n");
    }
    result
}

/// The reading of `read_passphrase_line` from any reader.
pub fn read_passphrase_from<R: Read>(stdin: &mut R, buf: &mut [u8], max: usize) -> Secret {
    assert!(buf.len() > max, "the buffer must hold one byte more than the limit");
    let mut n = 0usize;
    let mut one = [0u8; 1];
    let result = loop {
        match stdin.read(&mut one) {
            Ok(0) => break if n == 0 { Secret::End } else { Secret::Line(n) },
            Ok(_) => {
                if one[0] == b'\n' {
                    break Secret::Line(n);
                }
                if n >= max {
                    break Secret::TooLong;
                }
                buf[n] = one[0];
                n += 1;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break if n == 0 { Secret::End } else { Secret::Line(n) },
        }
    };
    one[0] = 0;
    std::hint::black_box(&one);
    result
}

/// The reading of `read_secret_line` from any reader (the tests read from memory): one byte per `read`.
pub fn read_secret_from<R: Read>(stdin: &mut R, buf: &mut [u8], max: usize) -> Secret {
    assert!(buf.len() > max, "the buffer must hold one byte more than the limit");
    let mut n = 0usize;
    let mut one = [0u8; 1];
    let result = loop {
        match stdin.read(&mut one) {
            Ok(0) => break if n == 0 { Secret::End } else { Secret::Line(n) },
            Ok(_) => {
                let c = one[0];
                if c == b'\n' {
                    if n == 0 {
                        continue;
                    }
                    break Secret::Line(n);
                }
                if n == 0 && c.is_ascii_whitespace() {
                    continue;
                }
                if n >= max {
                    break Secret::TooLong;
                }
                buf[n] = c;
                n += 1;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break if n == 0 { Secret::End } else { Secret::Line(n) },
        }
    };
    // the last byte read is not left in this frame (`black_box` keeps the store from being optimised away)
    one[0] = 0;
    std::hint::black_box(&one);
    match result {
        Secret::Line(mut n) => {
            while n > 0 && buf[n - 1] == b'\r' {
                buf[n - 1] = 0;
                n -= 1;
            }
            Secret::Line(n)
        }
        r => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(input: &[u8], max: usize) -> (Secret, Vec<u8>) {
        let mut buf = vec![0xAAu8; max + 1];
        let r = read_secret_from(&mut std::io::Cursor::new(input.to_vec()), &mut buf, max);
        (r, buf)
    }

    #[test]
    fn a_line_is_read_without_its_end_and_blank_lines_before_it_are_skipped() {
        let (r, b) = read(b"\n  \nabc\nrest\n", 8);
        assert_eq!(r, Secret::Line(3));
        assert_eq!(&b[..3], b"abc");
        assert_eq!(read(b"abc\r\n", 8).0, Secret::Line(3));
        assert_eq!(read(b"abc", 8).0, Secret::Line(3), "the end of the input ends the line");
        assert_eq!(read(b"", 8).0, Secret::End);
        assert_eq!(read(b"\n\n  \n", 8).0, Secret::End);
    }

    #[test]
    fn a_passphrase_line_keeps_every_byte_before_the_first_lf() {
        let mut buf = vec![0u8; 9];
        let r = read_passphrase_from(&mut std::io::Cursor::new(b"  a b \r\nrest\n".to_vec()), &mut buf, 8);
        assert_eq!(r, Secret::Line(7), "leading and trailing spaces and the CR are kept");
        assert_eq!(&buf[..7], b"  a b \r");
        assert_eq!(read_passphrase_from(&mut std::io::Cursor::new(b"\n".to_vec()), &mut buf, 8), Secret::Line(0));
        assert_eq!(read_passphrase_from(&mut std::io::Cursor::new(Vec::new()), &mut buf, 8), Secret::End);
        assert_eq!(read_passphrase_from(&mut std::io::Cursor::new(b"abcdefghi\n".to_vec()), &mut buf, 8), Secret::TooLong);
        assert_eq!(read_passphrase_from(&mut std::io::Cursor::new(b"abcdefgh\n".to_vec()), &mut buf, 8), Secret::Line(8));
    }

    #[test]
    fn the_screen_is_the_alternate_one_and_is_cleared_on_leaving_and_does_nothing_without_a_terminal() {
        assert!(SCREEN_ENTER.contains("\x1b[?1049h") && SCREEN_ENTER.contains("\x1b[2J"));
        assert!(SCREEN_LEAVE.contains("\x1b[?1049l") && SCREEN_LEAVE.contains("\x1b[2J") && SCREEN_LEAVE.contains("\x1b[3J"));
        // a test run has no terminal on standard input: nothing is entered, nothing is written
        if !crate::is_terminal(0) {
            let mut s = Screen::enter();
            assert!(!s.is_on());
            s.leave();
        }
    }

    #[test]
    fn a_line_longer_than_the_limit_is_too_long_and_the_rest_is_left_unread() {
        assert_eq!(read(&[b'a'; 8], 8).0, Secret::Line(8));
        let mut c = std::io::Cursor::new([&[b'a'; 9][..], b"\nnext\n"].concat());
        let mut buf = vec![0u8; 9];
        assert_eq!(read_secret_from(&mut c, &mut buf, 8), Secret::TooLong);
        assert!(c.position() <= 10, "stopped at the byte past the limit: {}", c.position());
    }
}
