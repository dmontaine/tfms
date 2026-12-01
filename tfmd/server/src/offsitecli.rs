// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd backup offsite init FOLDER` (backups stage 6, rows 57-68, 80): make an empty folder ready for off-site copies.  It runs in the
//! command line's OWN process (it touches the machine: a marker file, and installed a systemd drop-in and a restart); the system
//! database is told through the hidden `backup offsite-note` (the running server's socket when there is one, the files when not).
//! Installed (the data directory is `/var/lib/tfmd`) it is root only; with any other `--data-dir` it is the development form - no
//! root, no unit, no restart, the marker and the record only.  `now` and `verify` are ordinary `backup` verbs (`backupcli`).

use crate::admin::{fail, json_format, usage, Args};
use auth::jx::{self, Get};
use db::backup::offsite as far;
use std::path::{Path, PathBuf};
use text::json::Json;

const INIT_USAGE: &str = "Usage:
  tfmd backup offsite init FOLDER [--format json|text]
                                           make an EMPTY folder (an absolute path that exists) ready to hold off-site copies: a marker file
                                           in it and a record here. Installed it is for root and also lets the service write there (a
                                           systemd drop-in) and restarts it. Then `tfmd settings set backup_offsite_folder FOLDER`.
Every command takes [--data-dir DIR] [--key-file FILE].";

/// The sentence asked before the word `open` (backup design 5a / OPEN 38), when backups are open.
const OPEN_SENTENCE: &str = "Backups are OPEN: each holds its database's key in the clear, so anyone who reaches this folder - a cloud provider, whoever takes over the disk - can read everything in every copy, encrypted fields included. The tighter alternative is sealed backups (`tfmd backup security sealed`).\nType the word open to go on: ";

fn installed(a: &Args) -> bool {
    a.data_dir() == Path::new(crate::DEFAULT_DATA_DIR)
}

/// Where the data and the backups live, as real paths (the folder may not be inside, or hold, either).
fn guarded(a: &Args) -> Vec<PathBuf> {
    let data = a.data_dir();
    let backups = db::backup::root_of(&data);
    [data, backups].into_iter().map(|p| std::fs::canonicalize(&p).unwrap_or(p)).collect()
}

pub fn run_init(raw: &[Vec<u8>]) -> i32 {
    let a = match Args::parse(raw, &["data-dir", "key-file", "format", "socket"], &["help"]) {
        Ok(a) => a,
        Err(m) => return usage("backup", &format!("{}\n{}", m, INIT_USAGE)),
    };
    if a.flag("help") {
        oslayer::outln!("{}", INIT_USAGE);
        return 0;
    }
    let json = match json_format(&a) {
        Ok(j) => j,
        Err(m) => return crate::admin::fail_or_usage("backup", &m),
    };
    // pos: offsite, init, FOLDER
    if a.pos.len() != 3 {
        return usage("backup", &format!("say which folder: `tfmd backup offsite init FOLDER`\n{}", INIT_USAGE));
    }
    let given = a.pos[2].as_str();
    if !given.starts_with('/') {
        return usage("backup", &format!("the folder must be an absolute path (it starts with /): {:?} is not. Nothing was written", given));
    }
    let is_installed = installed(&a);
    if is_installed && oslayer::effective_uid() != Some(0) {
        return fail("backup", "`tfmd backup offsite init` on an installed machine is for root: run it with sudo (it lets the service write to the folder). Nothing was written");
    }
    // the folder: a real directory (never a link as the last component), empty, outside the data and the backups
    let md = match std::fs::symlink_metadata(given) {
        Ok(m) => m,
        Err(e) => return fail("backup", &format!("{}: {}. Make the folder (and mount the disk) first. Nothing was written", given, db::master::reason(&e))),
    };
    if md.file_type().is_symlink() {
        return fail("backup", &format!("{} is a link: name the folder itself (its real path is what is recorded). Nothing was written", given));
    }
    if !md.is_dir() {
        return fail("backup", &format!("{} is not a folder. Nothing was written", given));
    }
    let real = match std::fs::canonicalize(given) {
        Ok(r) => r,
        Err(e) => return fail("backup", &format!("{}: {}", given, db::master::reason(&e))),
    };
    if real == Path::new("/") || guarded(&a).iter().any(|g| real.starts_with(g) || g.starts_with(&real)) {
        return fail("backup", &format!("{} is the data directory, the backups folder, inside one of them or above one of them: the copies must be somewhere else. Nothing was written", real.display()));
    }
    let entries: Vec<String> = match std::fs::read_dir(&real) {
        Ok(rd) => rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n != "lost+found").collect(),
        Err(e) => return fail("backup", &format!("{}: {}", real.display(), db::master::reason(&e))),
    };
    if !entries.is_empty() {
        return fail("backup", &format!("{} must be empty (only lost+found may be there); it holds {}. A folder that already holds a marker or copies is not made ready again. Nothing was written", real.display(), entries.first().map(String::as_str).unwrap_or("something")));
    }
    // open backups: the second confirmation
    if let Ok(j) = crate::kitcli::note_verb(&a, "offsite-note", "open-backups", &[]) {
        if j.get("open") == Some(&Json::Bool(true)) {
            eprint!("{}", OPEN_SENTENCE);
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
            if line.trim() != "open" {
                return fail("backup", "the word open was not typed: the folder was not made ready");
            }
        }
    }
    let id = far::new_id();
    if let Err(m) = far::write_marker(&real, &id) {
        return fail("backup", &m);
    }
    let folder_text = real.display().to_string();
    let unit = is_installed;
    if let Err(m) = crate::kitcli::note_verb(&a, "offsite-note", "init", &[("folder", &folder_text), ("id", &id), ("unit", if unit { "true" } else { "false" })]) {
        let _ = std::fs::remove_file(real.join(far::MARKER));
        return fail("backup", &format!("the system database could not be told: {}", m));
    }
    let mut restarted = false;
    if unit {
        let dropin_dir = "/etc/systemd/system/tfmd.service.d";
        let text = format!("# written by `tfmd backup offsite init`: the service may write the off-site folder\n[Service]\nReadWritePaths={}\n", folder_text);
        let wrote = std::fs::create_dir_all(dropin_dir).and_then(|_| std::fs::write(format!("{}/tfmd-offsite.conf", dropin_dir), text));
        if let Err(e) = wrote {
            return fail("backup", &format!("the marker and the record are made, but the unit drop-in could not be written: {}", db::master::reason(&e)));
        }
        oslayer::errln!("tfmd backup: restarting tfmd.service so it can write {}", folder_text);
        let ok = std::process::Command::new("systemctl").arg("daemon-reload").status().map(|s| s.success()).unwrap_or(false) && std::process::Command::new("systemctl").args(["restart", "tfmd.service"]).status().map(|s| s.success()).unwrap_or(false);
        if !ok {
            return fail("backup", "the drop-in is written, but `systemctl restart tfmd.service` did not work: look at `journalctl -u tfmd.service`");
        }
        restarted = true;
    }
    let marker = real.join(far::MARKER).display().to_string();
    if json {
        oslayer::outln!("{}", jx::obj(vec![("state", jx::s("initialised")), ("folder", jx::s(&folder_text)), ("id", jx::s(&id)), ("marker", jx::s(&marker)), ("unit", jx::b(unit)), ("restarted", jx::b(restarted))]).to_text());
    } else {
        oslayer::outln!("{} is ready for off-site copies (marker {}{}).", folder_text, far::MARKER, if unit { ", the service may write it and was restarted" } else { "; development form: no unit was touched" });
        oslayer::outln!("Turn it on with `tfmd settings set backup_offsite_folder {}` (the recovery key must be proven kept first: `tfmd backup kit --verify --mark-kept`).", folder_text);
    }
    0
}
