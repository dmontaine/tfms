// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `wmv dump`: print the records of a database file (or, with `--sd`, of an SD hashed file as
//! `wmv conv` would import it) as canonical JSON Lines, sorted by id.

use conv::args::{self, Cli, Tool, DUMP_USAGE};
use conv::import::{cat, import, Encoding};
use conv::{print_skips, term};
use db::master;
use db::{Database, Error, Paths};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use store::{ks, Direction, Reader};

const BANNER: &str = "WebMV DUMP 0.1.0   Copyright (c) Donald Montaine";

/// Entry point of `wmv dump`: `args` is the command line after the subcommand name.
pub fn run(raw: &[Vec<u8>]) -> i32 {
    match args::parse(Tool::Dump, raw) {
        Cli::Help => {
            term::out_lines(&DUMP_USAGE);
            0
        }
        Cli::Version => {
            term::out(BANNER.as_bytes());
            0
        }
        Cli::Usage | Cli::Conv { .. } | Cli::ConvInto { .. } => {
            term::err_lines(&DUMP_USAGE);
            2
        }
        Cli::Message(m) => {
            term::err(m.as_bytes());
            2
        }
        Cli::Dump { sd: true, from, file, .. } => dump_sd(&file, from),
        Cli::Dump { sd: false, catalog, file, key_file, name, .. } => {
            dump_database(&file, key_file.as_deref(), name.as_deref(), catalog)
        }
    }
}

/// Print records, sorted, as canonical lines.
fn print_records(records: &[(Vec<u8>, Vec<u8>)]) {
    let mut all = Vec::new();
    for (id, data) in records {
        all.extend_from_slice(&record::encode_line(id, data));
    }
    oslayer::capture::write_out_bytes(&all);
}

fn dump_sd(file: &[u8], from: Encoding) -> i32 {
    match import(OsStr::from_bytes(file), from) {
        Ok(imp) => {
            print_skips(&imp.skips);
            print_records(&imp.records);
            i32::from(!imp.skips.is_empty())
        }
        Err(msg) => {
            term::err(&msg);
            2
        }
    }
}

fn fail(parts: &[&[u8]]) -> i32 {
    term::err(&cat(parts));
    2
}

/// What a stored record must be, as `wmv conv` writes it: an id that is valid UTF-8 without
/// NUL or a WebMV mark byte, and valid UTF-8 data.
fn record_faults(id: &[u8], data: &[u8]) -> Option<String> {
    let shown = dh::read::shown(id);
    if std::str::from_utf8(id).is_err() || id.iter().any(|&b| b == 0 || record::is_mark(b)) {
        return Some(format!("the id {} is not valid text", shown));
    }
    if std::str::from_utf8(data).is_err() {
        return Some(format!("record {} is not valid UTF-8", shown));
    }
    None
}

fn dump_database(arg: &[u8], key_file: Option<&[u8]>, name: Option<&[u8]>, catalog: bool) -> i32 {
    let arg_path = Path::new(OsStr::from_bytes(arg));
    if dh::read::looks_like_sd(arg_path) {
        return fail(&[arg, b" is an SD hashed file: read it with wmv dump --sd, or import it with wmv conv"]);
    }
    let paths = Paths::from_arg(arg_path);
    let data = paths.data.as_os_str().as_bytes();
    // Inside the running server the database is the one it has open already: no key is needed.
    if let Some(shared) = db::share::lookup(&paths.base) {
        return dump_open(&shared, arg, name, catalog);
    }
    // a database made under the product's first name (`NAME.tfmd`) is found by its old name here; the open below renames it once
    let present = Paths::of_existing(&paths.base).data;
    if let Err(e) = std::fs::File::open(&present) {
        return fail(&[b"cannot open ", data, b": ", master::reason(&e).as_bytes()]);
    }
    let opt = key_file.map(|k| Path::new(OsStr::from_bytes(k)).to_path_buf());
    let master_key = match master::resolve(opt.as_deref(), &paths.base, false) {
        Ok((k, _)) => k,
        Err(u) => {
            return fail(&[b"cannot read master key file ", u.path.as_os_str().as_bytes(), b": ", u.reason.as_bytes()]);
        }
    };
    let database = match Database::open(&paths.base, &master_key) {
        Ok(d) => d,
        Err(Error::Missing(p)) => {
            let reason = std::fs::File::open(&p).err().map_or("No such file or directory".to_string(), |e| master::reason(&e));
            return fail(&[b"cannot open ", p.as_os_str().as_bytes(), b": ", reason.as_bytes()]);
        }
        Err(Error::KeyFile(m)) => return fail(&[data, b" cannot be opened: ", m.as_bytes()]),
        Err(Error::Store(store::Error::WrongKey)) => {
            return fail(&[data, b" cannot be opened: the key is wrong or the file is damaged"]);
        }
        // Another process owns the database: nothing is damaged (ruling E4b).
        Err(e @ Error::InUse { .. }) => return fail(&[e.to_string().as_bytes()]),
        // A problem of one of the other files names it (the audit journal, the archive).
        Err(e @ Error::File { .. }) => return fail(&[e.to_string().as_bytes()]),
        Err(e) => return fail(&[data, b" is damaged: ", e.to_string().as_bytes()]),
    };
    dump_open(&database, arg, name, catalog)
}

/// Prints the catalog or one file of an open database.
fn dump_open(database: &Database, arg: &[u8], name: Option<&[u8]>, catalog: bool) -> i32 {
    let data = database.paths().data.as_os_str().as_bytes();
    if catalog {
        return match catalog::filerec::rows(database.store().as_ref()) {
            Ok(rows) => {
                print_records(&rows);
                0
            }
            Err(e) => fail(&[data, b" is damaged: ", e.to_string().as_bytes()]),
        };
    }
    match read_file(database.store(), name) {
        Ok(records) => {
            print_records(&records);
            0
        }
        Err(Problem::Damaged(d)) => fail(&[data, b" is damaged: ", d.as_bytes()]),
        Err(Problem::Message(m)) => fail(&[arg, b" ", m.as_bytes()]),
    }
}

enum Problem {
    Damaged(String),
    Message(String),
}

/// The records of one file of the database, each checked, sorted by id (the store's order).
fn read_file(store: &store::ReadOnly,name: Option<&[u8]>) -> Result<Vec<(Vec<u8>, Vec<u8>)>, Problem> {
    let damaged = |e: store::Error| Problem::Damaged(e.to_string());
    let files = catalog::filerec::list(store).map_err(damaged)?;
    let row = match name {
        Some(n) => match files.iter().find(|(r, _)| r.name.as_bytes() == n) {
            Some(r) => &r.0,
            None => return Err(Problem::Message(format!("holds no file named {}", dh::read::shown(n)))),
        },
        None => match files.as_slice() {
            [one] => &one.0,
            [] => return Err(Problem::Message("holds no files".to_string())),
            many => return Err(Problem::Message(format!("holds {} files: name one with --file", many.len()))),
        },
    };
    let ks_no = Some(row.ks).filter(|k| *k >= ks::FIRST_USER).ok_or_else(|| Problem::Damaged(format!("the file record of {} is not valid", dh::read::shown(row.name.as_bytes()))))?;
    let records = store.range(ks_no, None, None, Direction::Forward, None).map_err(damaged)?;
    for (id, data) in &records {
        if let Some(d) = record_faults(id, data) {
            return Err(Problem::Damaged(d));
        }
    }
    Ok(records)
}
