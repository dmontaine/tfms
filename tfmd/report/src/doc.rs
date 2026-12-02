// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The laid-out report: what a run produces and every renderer reads.  It holds NO data access and no
//! layout decisions of a medium - bands of rows of cells with their text already worked out (values
//! formatted, aggregates computed over the whole data, masked values masked).  The page numbers are the one
//! thing left open (`Piece::Page`, `Piece::Pages`), because only a renderer knows where a page ends.
//! HTML, plain text and CSV read it today; the .ods, .odt and PDF writers of the later stages read the
//! same model, so a new output never re-evaluates a report.

use crate::model::{Align, PageSetup};

#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    Lit(String),
    Page,
    Pages,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Text(Vec<Piece>),
    /// A horizontal rule across the cell.
    Rule,
    /// A chart, already worked out into shapes and a data table (see [`crate::chart`]).
    Chart(Box<crate::chart::Chart>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct DCell {
    pub content: Content,
    /// Percent of the line, as the report gave it or worked out for the elements that gave none.
    pub width: u32,
    pub align: Align,
    pub bold: bool,
    pub italic: bool,
    pub border: bool,
    pub size: Option<u32>,
}

impl DCell {
    /// The text of a cell with the page numbers filled in (a rule has none; a chart is its title and data table).
    pub fn text(&self, page: usize, pages: usize) -> String {
        match &self.content {
            Content::Rule => String::new(),
            Content::Chart(c) => c.text_lines().join("\n"),
            Content::Text(ps) => ps
                .iter()
                .map(|p| match p {
                    Piece::Lit(s) => s.clone(),
                    Piece::Page => page.to_string(),
                    Piece::Pages => pages.to_string(),
                })
                .collect(),
        }
    }
    pub fn has_page_number(&self) -> bool {
        matches!(&self.content, Content::Text(ps) if ps.iter().any(|p| !matches!(p, Piece::Lit(_))))
    }
}

pub type Row = Vec<DCell>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    ReportHeader,
    GroupHeader,
    Detail,
    NestedHeader,
    NestedDetail,
    NestedFooter,
    GroupFooter,
    ReportFooter,
}

impl BlockKind {
    pub fn class(self) -> &'static str {
        match self {
            BlockKind::ReportHeader => "report-header",
            BlockKind::GroupHeader => "group-header",
            BlockKind::Detail => "detail",
            BlockKind::NestedHeader => "nested-header",
            BlockKind::NestedDetail => "nested-detail",
            BlockKind::NestedFooter => "nested-footer",
            BlockKind::GroupFooter => "group-footer",
            BlockKind::ReportFooter => "report-footer",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub kind: BlockKind,
    /// How deep the band is: a break level (0 is the outermost) or, for nested bands, one more than the last level.
    pub depth: usize,
    /// Start a new page before this block (a break level's `new_page`).
    pub new_page: bool,
    pub rows: Vec<Row>,
}

/// The data as a plain table, for CSV (and the spreadsheet outputs to come).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Grid {
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Doc {
    pub title: String,
    pub page: PageSetup,
    pub page_header: Vec<Row>,
    pub page_footer: Vec<Row>,
    pub body: Vec<Block>,
    pub table: Grid,
    /// Things the person running the report should know (rows skipped, a column masked ...).
    pub notes: Vec<String>,
    /// The number of records of the data.
    pub records: usize,
}
