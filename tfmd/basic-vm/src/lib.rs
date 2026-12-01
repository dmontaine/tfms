// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `basic-vm`: the stack VM for tfmd BASIC (design sections 1, 5-9) and `tfmd test`.
//!
//! The VM owns all of its state (no Rust recursion for CALL, GOSUB or TRY), so a program that waits
//! for INPUT is *parked* by returning [`Outcome::Suspended`] and resumed with [`Vm::provide_line`].
//!
//! Stub interfaces (the other parts are not built yet): [`value::CatalogView`] (the `catalog` crate
//! will implement it), [`Executor`] (EXECUTE QUERY / COMMAND and CALL stubs; the query engine will
//! implement it), [`InputSource`] and [`Output`] (the terminal or a captured buffer).

mod b2a;
mod catalog_view;
pub mod computed;
mod conv;
mod enhance;
mod error;
mod files;
pub mod format;
mod funcs;
mod loops;
pub mod harness;
mod os;
mod records;
mod value;
mod vm;

pub use conv::{civil_from_days, days_from_civil, fmt as format_value, iso_time_to_secs, iso_to_mv, mv_to_iso, oconv, temporal_iso, temporal_stored};
pub use error::{Raise, RunError, StackEntry};
pub use value::*;
pub use vm::*;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Limits that apply to every run (design section 8).
#[derive(Clone, Debug)]
pub struct Limits {
    pub time: Option<Duration>,
    /// Bytes of values held by variables and matrices (allocation accounting).
    pub memory: usize,
    pub output: usize,
    pub call_depth: usize,
    pub gosub_depth: usize,
    /// The instructions a run may take (a formula's budget, `formula_steps`); None: no budget.
    pub steps: Option<u64>,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { time: Some(Duration::from_secs(limits::RUN_SECONDS)), memory: limits::RUN_MEMORY_BYTES, output: limits::RUN_OUTPUT_BYTES, call_depth: limits::CALL_DEPTH, gosub_depth: limits::GOSUB_DEPTH, steps: None }
    }
}

/// The one clock reading of a run (design section 7), injectable for tests.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub unix_seconds: i64,
    /// The database's time zone as an offset from UTC (a fixed offset until zones are in the catalog).
    pub utc_offset_seconds: i32,
}

impl Clock {
    pub fn system() -> Clock {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        Clock { unix_seconds: n, utc_offset_seconds: 0 }
    }
    fn local(&self) -> i64 {
        self.unix_seconds + self.utc_offset_seconds as i64
    }
    /// Day number (31 Dec 1967 = 0).
    pub fn day_number(&self) -> i64 {
        self.local().div_euclid(86400) + 732
    }
    pub fn seconds_of_day(&self) -> i64 {
        self.local().rem_euclid(86400)
    }
    /// From `YYYY-MM-DDTHH:MM:SS` (a test's frozen time).
    pub fn parse(s: &str, offset: i32) -> Option<Clock> {
        let (d, t) = s.split_once('T').unwrap_or((s, "00:00:00"));
        let day = conv::iso_to_mv(d)?;
        let secs = conv::iso_time_to_secs(t)?;
        Some(Clock { unix_seconds: (day - 732) * 86400 + secs - offset as i64, utc_offset_seconds: offset })
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub limits: Limits,
    pub clock: Clock,
    pub seed: u64,
    pub coverage: bool,
    /// Where `tfmd` echoes screen codes: true writes ANSI sequences for `@(col,row)`.
    pub ansi: bool,
    /// Treat the run as reachable from the API: no list 0, no DATA, EXECUTE of built text refused.
    pub api_run: bool,
    /// Lines on a printed page (HEADING / FOOTING break pages with it).
    pub page_length: usize,
    /// A computed field's run: reading is allowed, anything that writes, deletes, locks for
    /// update or executes a command is a run-time error (`sys.read_only`).
    pub read_only: bool,
    /// Sequential files and OSREAD / OSWRITE are never available to this run (a computed field, a trigger).
    pub no_os: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config { limits: Limits::default(), clock: Clock::system(), seed: 1, coverage: false, ansi: true, api_run: false, page_length: 66, read_only: false, no_os: false }
    }
}

/// What a program wants of a file: the caller's grants are asked for each of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    Read,
    Write,
    Delete,
}

/// The grants a run is held to (design section 10): asked at every READ, WRITE, DELETE, CLEARFILE and
/// SELECT.  A run with none (the command line, `tfmd test`) is unrestricted.
pub trait Access: Send + Sync {
    /// `Err(reason)` refuses.
    fn allow(&self, file: &str, need: Need) -> Result<(), String>;
}

/// Why a program may not use the operating system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OsDenied {
    /// The user has no `os` grant.
    NoGrant,
    /// No administrator trusted this source (by hash).
    NotApproved,
    /// This kind of run never gets `os`.
    Never(String),
}

/// A trusted program's reach: the paths its helper is confined to (`write` = may change them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OsPermit {
    pub program: String,
    pub hash: u64,
    pub paths: Vec<(String, bool)>,
}

/// One request to the helper process: an operation name and its arguments (text; handles are numbers).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OsRequest {
    pub op: &'static str,
    pub path: String,
    pub data: String,
    pub handle: u32,
    pub mode: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OsReply {
    Ok,
    Handle { handle: u32, existed: bool },
    Text(String),
    /// The path does not exist, or the file has no more lines: the ELSE branch.
    Missing,
    /// A real failure (confinement, permission, I/O): ON ERROR, else a run-time error.
    Failed(String),
}

/// The helper process of one trusted program, for one run.  Dropping it ends the process.
pub trait OsSession: Send {
    fn call(&mut self, req: &OsRequest) -> Result<OsReply, String>;
}

/// What the host decides for a run: definer rights and the `os` double trust.
pub trait Trust: Send + Sync {
    /// The grants a program that declares `RUNS AS` runs with, when an administrator trusted its source; None otherwise.
    fn definer(&self, prog: &basic_compile::Program) -> Option<Arc<dyn Access>>;
    /// May this program's statements reach the operating system?
    fn os_permit(&self, prog: &basic_compile::Program) -> Result<OsPermit, OsDenied>;
    /// Starts the helper process confined to the permit.
    fn os_spawn(&self, permit: &OsPermit) -> Result<Box<dyn OsSession>, String>;
}

/// Cancellation: set from another thread; checked at loop back-edges, calls and inside long built-ins.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> CancelToken {
        CancelToken::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Where PRINT and CRT go.
pub trait Output: Send {
    fn write(&mut self, text: &str);
}

/// A captured buffer (tests, API runs); clone the handle to read it while the VM owns the other.
#[derive(Clone, Default)]
pub struct SharedBuffer(pub Arc<Mutex<String>>);

impl SharedBuffer {
    pub fn new() -> SharedBuffer {
        SharedBuffer::default()
    }
    pub fn text(&self) -> String {
        self.0.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl Output for SharedBuffer {
    fn write(&mut self, text: &str) {
        if let Ok(mut g) = self.0.lock() {
            g.push_str(text);
        }
    }
}

/// The process's standard output.
pub struct StdoutOutput;

impl Output for StdoutOutput {
    fn write(&mut self, text: &str) {
        use std::io::Write;
        let so = std::io::stdout();
        let mut l = so.lock();
        let _ = l.write_all(text.as_bytes());
        let _ = l.flush();
    }
}

pub enum InputResult {
    Line(String),
    Eof,
    /// Nothing yet: the VM parks and the caller resumes it with `provide_line`.
    Pending,
}

pub trait InputSource: Send {
    fn read_line(&mut self, prompt: &str) -> InputResult;
}

/// Scripted INPUT: each call takes the next line; running out is a loud error, never a hang.
pub struct Scripted(pub VecDeque<String>);

impl Scripted {
    pub fn new(lines: &[&str]) -> Scripted {
        Scripted(lines.iter().map(|s| s.to_string()).collect())
    }
}

impl InputSource for Scripted {
    fn read_line(&mut self, _prompt: &str) -> InputResult {
        match self.0.pop_front() {
            Some(l) => InputResult::Line(l),
            None => InputResult::Eof,
        }
    }
}

/// Always parks (a browser terminal: the line arrives later).
pub struct Parked;

impl InputSource for Parked {
    fn read_line(&mut self, _prompt: &str) -> InputResult {
        InputResult::Pending
    }
}

/// Standard input lines.
pub struct StdinInput;

impl InputSource for StdinInput {
    fn read_line(&mut self, _prompt: &str) -> InputResult {
        let mut s = String::new();
        match std::io::stdin().read_line(&mut s) {
            Ok(0) | Err(_) => InputResult::Eof,
            Ok(_) => InputResult::Line(s.trim_end_matches(['\n', '\r']).to_string()),
        }
    }
}

/// One EXECUTE handed to the executor.
#[derive(Clone, Debug, Default)]
pub struct ExecRequest {
    /// 0 plain sentence, 1 QUERY, 2 COMMAND.
    pub kind: u8,
    pub text: String,
    pub using: Vec<String>,
    /// The values given by name (`using limit = lim`): the sentence's `:limit` takes the value, as a value, never as text of the sentence.
    pub named: Vec<(String, String)>,
    /// The DATA queue, handed to the command; it must consume all of it.
    pub data: Vec<String>,
    /// List 0 as the command sees it.
    pub list0: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default)]
pub struct ExecResult {
    pub output: String,
    pub status: i64,
    pub returning: String,
    /// A list the command left active (`SELECT ...`): becomes list 0.
    pub list: Option<Vec<String>>,
    /// How many DATA values it consumed.
    pub consumed: usize,
}

/// EXECUTE and the stubs for CALL.  The query engine implements it later; `tfmd test` implements it
/// from the test's stub table.
pub trait Executor: Send {
    fn execute(&mut self, req: &ExecRequest) -> Result<ExecResult, String>;
    /// A stub for `CALL name(args)`: the new value of each argument (None = unchanged), or `None`
    /// when there is no stub (the deployment is then searched).
    fn call_stub(&mut self, _name: &str, _args: &[String]) -> Option<Result<Vec<Option<String>>, String>> {
        None
    }
}

/// The state that outlives one run: the console or API session (design section 9).
#[derive(Clone, Debug, Default)]
pub struct SessionState {
    pub commons: std::collections::HashMap<String, Vec<Value>>,
    /// Lists 0-10.
    pub lists: Vec<Option<SelList>>,
    pub saved_lists: std::collections::HashMap<String, Vec<String>>,
    pub at_vars: std::collections::HashMap<String, String>,
}

/// The way a run that did not fail ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Finished,
    Suspended { prompt: String },
}
