// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `programs`: what a database does with BASIC programs once they exist (BASIC design sections
//! 1, 8, 9 and 10; E5c).
//!
//! * [`deploy`]: a bundle of `.bas` sources is checked and compiled; if every program compiles,
//!   the sources and their digests are stored (the `PROGRAMS`, `PROJECT_FILES`, `DEPLOY_VERSIONS`
//!   and `DEPLOY_FROZEN` keyspaces, one kind in each) as ONE atomic deployment with a version
//!   number; `pull` reads them back. Programs are compiled in memory
//!   and cached by (source digest, catalog version): no object code is ever stored.
//! * [`runner`]: one run of a deployed program as a caller, with the caller's grants, definer
//!   rights for an approved `RUNS AS` subroutine, and the `os` double approval.
//! * [`approve`]: an administrator's approvals, by source digest.
//! * [`oshelper`]: the out-of-process helper that sequential files and OSREAD / OSWRITE run in,
//!   confined to the paths of an approval.
//! * [`jobs`]: programs run in the server on demand or on a simple schedule, output captured.
//! * [`apitypes`]: the typed signature of an API subroutine, JSON in and out.

pub mod apitypes;
pub mod approve;
pub mod deploy;
pub mod jobs;
pub mod oshelper;
pub mod runner;
pub mod schedule;

use store::ks::AUDIT_PROJECT;
// The audit entries about a program, a job or an approval name the project as their file.

/// The largest source of one program (1 MB).
pub const MAX_SOURCE: usize = limits::PROGRAM_SOURCE_BYTES;
/// The most programs one deployment holds.
pub const MAX_PROGRAMS: usize = limits::PROGRAMS_PER_DEPLOYMENT;

/// A deployed program's name: its file name without `.bas`, lower case.
pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && !n.starts_with('.') && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'$' | b'%' | b'-'))
}

pub(crate) fn key_appr(name: &str) -> Vec<u8> {
    format!("appr/{}", name).into_bytes()
}

pub(crate) const KEY_META: &[u8] = b"meta";

pub(crate) fn now_ms() -> u64 {
    journal::audit::now_ms()
}

/// An audit entry about the programs of a database.
pub(crate) fn audit_entry(database: &str, actor: &str, client: &str, what: &str, action: journal::audit::Action, after: Option<Vec<u8>>) -> journal::audit::Entry {
    journal::audit::Entry {
        time_ms: now_ms(),
        session: 0,
        actor: actor.to_string(),
        client: client.to_string(),
        database: database.to_string(),
        file: AUDIT_PROJECT,
        record_id: what.as_bytes().to_vec(),
        fields: Vec::new(),
        action,
        outcome: journal::audit::Outcome::Success,
        before: None,
        after,
    }
}

/// The lower-case hex of a digest.
pub fn hex(d: &[u8; 32]) -> String {
    crypto::to_hex(d)
}
