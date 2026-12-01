// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The line of a database (backup design 3): a number, 0 when the database is made, raised by every swap.  It is kept in
//! `DATA/NAME.line` (a small JSON file, written whole and renamed; absent means line 0 with no parent) and copied into
//! every manifest the database makes.  A backup on another line than the database's current one, or on an ancestor
//! line past the position the line forked at, is never used by a restore and never counted by retention.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use text::json::{self, Json};

/// Where a database's line is: the line number, its parent line and the position it left the parent at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Line {
    pub number: u64,
    pub parent: Option<u64>,
    pub fork_position: Option<u64>,
}

/// `DATA/NAME.line` for the database whose path without extension is `base`.
pub fn path_of(base: &Path) -> PathBuf {
    let mut s = base.as_os_str().to_owned();
    s.push(".line");
    PathBuf::from(s)
}

fn opt(v: Option<u64>) -> Json {
    v.map_or(Json::Null, |n| Json::Num(n.to_string()))
}

impl Line {
    pub fn to_json(&self) -> Json {
        Json::Obj(vec![("number".into(), Json::Num(self.number.to_string())), ("parent".into(), opt(self.parent)), ("fork_position".into(), opt(self.fork_position))])
    }

    pub fn from_json(j: &Json) -> Option<Line> {
        let Json::Obj(o) = j else { return None };
        let get = |k: &str| o.iter().find(|(n, _)| n == k).map(|(_, v)| v);
        let num = |v: Option<&Json>| match v {
            Some(Json::Num(t)) => t.parse::<u64>().ok(),
            _ => None,
        };
        Some(Line { number: num(get("number"))?, parent: num(get("parent")), fork_position: num(get("fork_position")) })
    }
}

/// The line of the database at `base`: line 0 when it has never been swapped (or the file cannot be read).
pub fn read(base: &Path) -> Line {
    std::fs::read_to_string(path_of(base)).ok().and_then(|t| json::parse(t.trim()).ok()).and_then(|j| Line::from_json(&j)).unwrap_or_default()
}

/// Writes the line of the database at `base`: a file made whole beside it, fsynced and renamed.
pub fn write(base: &Path, line: &Line) -> std::io::Result<()> {
    let target = path_of(base);
    let mut tmp = target.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let _ = std::fs::remove_file(&tmp);
    {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        f.write_all(format!("{}\n", line.to_json().to_text()).as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &target)?;
    if let Some(dir) = target.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::File::open(dir).and_then(|d| d.sync_all())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_kept_in_a_small_file_and_none_means_line_zero() {
        let dir = std::env::temp_dir().join(format!("tfmd-line-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("main");
        assert_eq!(read(&base), Line::default());
        let l = Line { number: 3, parent: Some(1), fork_position: Some(40) };
        write(&base, &l).unwrap();
        assert_eq!(read(&base), l);
        write(&base, &Line { number: 4, parent: Some(3), fork_position: None }).unwrap();
        assert_eq!(read(&base).number, 4);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
