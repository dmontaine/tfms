// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `wmv-basic-lsp`: the WebMV BASIC language server on standard input and output
//! (the same as `wmv basic lsp` once the CLI carries it).

fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(basic_lsp::run_stdio() as u8)
}
