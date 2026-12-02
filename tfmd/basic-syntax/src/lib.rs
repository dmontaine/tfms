// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `basic-syntax`: the lexer, a recovering parser and the formatter for WebMV BASIC (SD BASIC plus
//! WebMV's additions).  Standard library only.
//!
//! * [`parse`] never fails: it returns the tree and the syntax errors it recovered from.
//! * [`format_program`] writes the one canonical layout; parse, format, parse gives the same tree.
//! * [`tables`] holds the statement, keyword, operator and directive tables `describe --json` is built from.

pub mod ast;
pub mod mask;
pub mod codes;
pub mod format;
pub mod lexer;
pub mod parser;
pub mod sentence;
pub mod tables;
pub mod walk;

/// How deeply BASIC source may nest (brackets, unary operators, operators in a chain, blocks): the limits registry's "Program nesting".
/// The parser counts it on the way down and stops reading at the level that passes it, so no recursion past it is ever made.
pub const MAX_DEPTH: usize = limits::BASIC_DEPTH;

/// The code of the diagnostic for source nested past [`MAX_DEPTH`].
pub const TOO_DEEP: &str = "basic.too_deep";

pub use ast::*;
pub use format::{format_expr, format_program};
pub use parser::{for_var, parse, parse_old, parse_with, parse_with_opts};
