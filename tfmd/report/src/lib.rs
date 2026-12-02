// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `report`: the report writer (report design, stage 1): the `report/1` model, the deploy check, a run that
//! works a report out against the query engine under the caller's rights into a laid-out [`doc::Doc`], and
//! the renderers that read it.
//!
//! * [`model`]: what a `reports/NAME.report.json` file says (its shape, and so its JSON Schema, is described
//!   with the other project formats in the studio crate).
//! * [`bind`]: the columns a report's data returns, learned by resolving the query - no data read.
//! * [`check`]: the deploy checks; [`expr`], [`fmt`], [`interp`]: formulas, display formats and text
//!   interpolation; [`params`]: typed parameters.
//! * [`run`]: runs a report into a [`doc::Doc`]; [`default`]: the generated list report of a file.
//! * [`html`], [`textout`], [`csv`], [`pdf`]: the renderers.  An .ods or .odt writer is another reader of the same
//!   `Doc`: nothing in a run depends on the medium.
//! * Stage 2, the PDF and the printer: [`pdf`] (layout and file), [`fonts`] (fonts found on the machine), [`shape`]
//!   (text to glyphs); [`ipp`] (a loopback-only IPP client for CUPS) and [`printers`] (the printers a database may use).

pub mod bind;
pub mod chart;
pub mod check;
pub mod csv;
pub mod default;
pub mod doc;
pub mod expr;
pub mod fmt;
pub mod fonts;
pub mod html;
pub mod interp;
pub mod ipp;
pub mod model;
pub mod params;
pub mod pdf;
pub mod printers;
pub mod run;
pub mod shape;
pub mod textout;

pub use check::{check, CheckEnv, Problem};
pub use doc::Doc;
pub use model::{Report, SavedQuery};
pub use run::{run, ReportError, RunEnv, RunOpts};
