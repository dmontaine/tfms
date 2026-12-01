// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! One owner per database means one owner per PROCESS too: a running server enables sharing, and
//! from then on every `Database::open` / `create` in the process hands out the one open database
//! (a clone: the handles share the store, the locks, the journals, the catalog and the file lock).
//! This is how the administration commands the server carries out for a client (local
//! administration) see exactly the state the API sees. Without `enable` nothing is shared and a
//! second open of an owned database is refused, as before.

use crate::Database;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

static REG: Mutex<Option<HashMap<PathBuf, Database>>> = Mutex::new(None);

/// Turns sharing on for this process.
pub fn enable() {
    let mut r = REG.lock().unwrap_or_else(|e| e.into_inner());
    if r.is_none() {
        *r = Some(HashMap::new());
    }
}

fn key(base: &Path) -> PathBuf {
    let name = base.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    match base.parent().map(|p| if p.as_os_str().is_empty() { Path::new(".") } else { p }).and_then(|p| std::fs::canonicalize(p).ok()) {
        Some(p) => p.join(name),
        None => base.to_path_buf(),
    }
}

/// The open database at `base`, when sharing is on and this process has it open.
pub fn lookup(base: &Path) -> Option<Database> {
    let mut g = gate();
    g.lookup(base)
}

/// Drops every shared database whose files are in `dir` (the server stopping), so their locks end.
pub fn forget_dir(dir: &Path) {
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if let Some(m) = REG.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        m.retain(|k, _| k.parent() != Some(dir.as_path()));
    }
}

/// Held while a database is being opened or made, so two threads never race to the one lock.
pub(crate) struct Gate(MutexGuard<'static, Option<HashMap<PathBuf, Database>>>);

pub(crate) fn gate() -> Gate {
    Gate(REG.lock().unwrap_or_else(|e| e.into_inner()))
}

impl Gate {
    pub(crate) fn lookup(&mut self, base: &Path) -> Option<Database> {
        let m = self.0.as_mut()?;
        let k = key(base);
        match m.get(&k) {
            Some(d) if d.holds_lock_at(&k) => Some(d.clone()),
            Some(_) => {
                // Deleted and made again: this entry is stale.
                m.remove(&k);
                None
            }
            None => None,
        }
    }

    pub(crate) fn publish(&mut self, base: &Path, d: &Database) {
        if let Some(m) = self.0.as_mut() {
            m.insert(key(base), d.clone());
        }
    }
}
