// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Writing lines to the two standard streams (messages may hold arbitrary path bytes).

/// One line to standard output (or, for the server carrying out a command, its capture).
pub fn out(bytes: &[u8]) {
    let mut line = bytes.to_vec();
    line.push(b'\n');
    oslayer::capture::write_out_bytes(&line);
}

/// One line to standard error.
pub fn err(bytes: &[u8]) {
    let mut line = bytes.to_vec();
    line.push(b'\n');
    oslayer::capture::write_err_bytes(&line);
}

/// Several lines (each already without a newline) to standard error.
pub fn err_lines(lines: &[&str]) {
    for l in lines {
        err(l.as_bytes());
    }
}

/// Several lines to standard output.
pub fn out_lines(lines: &[&str]) {
    for l in lines {
        out(l.as_bytes());
    }
}
