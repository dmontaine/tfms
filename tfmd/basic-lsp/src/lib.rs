// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `basic-lsp`: the language server of tfmd BASIC (the Language Server Protocol over standard input and
//! output).  It reuses the compiler's own machinery: `basic-syntax` parses and formats, `basic-check` finds
//! the diagnostics (with their stable codes and machine fixes) and holds the language reference.
//!
//! * [`run`] serves one session over any reader and writer (a test uses in-memory pipes); [`run_stdio`]
//!   serves standard input and output.  The binary is `tfmd-basic-lsp`; `tfmd basic lsp` is the same call.
//! * [`Server::handle`] is the pure core: one message body in, the messages to send out.
//!
//! Nothing is written to disk.  Standard library and workspace crates only.

pub mod pos;
pub mod reference;
pub mod rpc;
pub mod server;

pub use server::Server;

use rpc::{error_response, read_frame, write_message, Frame, INVALID_REQUEST};
use std::io::{BufRead, Write};
use text::json::Json;

/// Serve one session; the return value is the process exit code (0 when `shutdown` came before `exit`).
pub fn run<R: BufRead, W: Write>(mut input: R, mut output: W) -> i32 {
    let mut srv = Server::new();
    loop {
        let msgs = match read_frame(&mut input) {
            Frame::Eof => return srv.eof_code(),
            Frame::Bad(why) => vec![error_response(&Json::Null, INVALID_REQUEST, &format!("Invalid Request: {}", why))],
            Frame::TooBig(n) => vec![error_response(&Json::Null, INVALID_REQUEST, &format!("Invalid Request: a message of {} bytes is too large", n))],
            Frame::Body(b) => srv.handle(&b),
        };
        for m in &msgs {
            if write_message(&mut output, m).is_err() {
                return 1;
            }
        }
        if let Some(code) = srv.exit {
            return code;
        }
    }
}

/// Serve standard input and output.
pub fn run_stdio() -> i32 {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    run(stdin.lock(), stdout.lock())
}
