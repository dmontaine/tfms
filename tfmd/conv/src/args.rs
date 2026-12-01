// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The command lines of `tfmd conv` and `tfmd dump`.

use crate::import::Encoding;

pub const CONV_USAGE: [&str; 4] = [
    "usage: tfmd conv [--from utf8|latin1] [--key-file FILE] [--merge-nfc-equal] [--dict <dictionary> [--json]] <source> <target>",
    "       tfmd conv [--from utf8|latin1] [--key-file FILE] [--merge-nfc-equal] [--data-dir DIR] <source> --into <database> [--file NAME] [--dict <dictionary> [--json]]",
    "       tfmd conv [--from utf8|latin1] [--merge-nfc-equal] --dict <dictionary> --dry-run [--json] [--file NAME] <source> [<target> | --into <database>]",
    "  --dict reads the SD dictionary of <source> and describes the imported file in the catalog; --dry-run prints the report and writes nothing",
];
pub const DUMP_USAGE: [&str; 3] = [
    "usage: tfmd dump [--key-file FILE] [--file NAME] <database>",
    "       tfmd dump --catalog [--key-file FILE] <database>",
    "       tfmd dump --sd [--from utf8|latin1] <file>",
];

/// What an argument list asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Cli {
    Help,
    Version,
    Usage,
    /// A bad option value: the message for standard error.
    Message(String),
    /// `merge_nfc` is `--merge-nfc-equal`: source ids that are the same id once written in NFC
    /// form are merged into one record (without it the import is refused).
    /// `dict` is the SD dictionary of the file, imported into the catalog; `dry_run` prints the
    /// report and writes nothing; `json` makes the report one JSON document.
    /// An empty `target` is `--dict D --dry-run SOURCE` with no database named; `name` is `--file`
    /// (a dry run only).
    Conv { from: Encoding, source: Vec<u8>, target: Vec<u8>, name: Option<Vec<u8>>, key_file: Option<Vec<u8>>, merge_nfc: bool, dict: Option<Vec<u8>>, dry_run: bool, json: bool },
    /// Import into an EXISTING database as a new file (`--file` names it).
    /// `data_dir` is where a database NAME (no `/`, not ending `.tfmd`) is looked for.
    ConvInto { from: Encoding, source: Vec<u8>, into: Vec<u8>, name: Option<Vec<u8>>, key_file: Option<Vec<u8>>, dict: Option<Vec<u8>>, data_dir: Option<Vec<u8>>, merge_nfc: bool, dry_run: bool, json: bool },
    /// `file` is the database (or, with `sd`, the SD hashed file); `name` is `--file`: which of
    /// the database's files to print.
    Dump { sd: bool, catalog: bool, from: Encoding, file: Vec<u8>, key_file: Option<Vec<u8>>, name: Option<Vec<u8>> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Conv,
    Dump,
}

fn encoding(v: &[u8]) -> Result<Encoding, Cli> {
    match v {
        b"utf8" => Ok(Encoding::Utf8),
        b"latin1" => Ok(Encoding::Latin1),
        _ => Err(Cli::Message(format!(
            "unknown text encoding {}: use utf8 or latin1",
            String::from_utf8_lossy(v)
        ))),
    }
}

pub fn parse(tool: Tool, args: &[Vec<u8>]) -> Cli {
    if args.len() == 1 {
        if args[0] == b"--help" {
            return Cli::Help;
        }
        if args[0] == b"--version" {
            return Cli::Version;
        }
    }
    let mut from = Encoding::Utf8;
    let mut from_given = false;
    let mut catalog = false;
    let mut sd = false;
    let mut key_file: Option<Vec<u8>> = None;
    let mut name: Option<Vec<u8>> = None;
    let mut into: Option<Vec<u8>> = None;
    let mut dict: Option<Vec<u8>> = None;
    let mut data_dir: Option<Vec<u8>> = None;
    let mut merge_nfc = false;
    let mut dry_run = false;
    let mut json = false;
    let mut paths: Vec<Vec<u8>> = Vec::new();
    let mut i = 0;
    let mut options_done = false;
    while i < args.len() {
        let a = &args[i];
        i += 1;
        if options_done || a.first() != Some(&b'-') {
            paths.push(a.clone());
            continue;
        }
        if a == b"--" {
            options_done = true;
            continue;
        }
        // An option with a value: joined by `=` or the next argument.
        let mut value_of = |name: &[u8]| -> Option<Option<Vec<u8>>> {
            if a == name {
                if i < args.len() {
                    i += 1;
                    Some(Some(args[i - 1].clone()))
                } else {
                    Some(None)
                }
            } else if a.starts_with(name) && a.get(name.len()) == Some(&b'=') {
                Some(Some(a[name.len() + 1..].to_vec()))
            } else {
                None
            }
        };
        if let Some(v) = value_of(b"--from") {
            let Some(v) = v else { return Cli::Usage };
            match encoding(&v) {
                Ok(e) => from = e,
                Err(m) => return m,
            }
            from_given = true;
        } else if let Some(v) = value_of(b"--key-file") {
            let Some(v) = v else { return Cli::Usage };
            key_file = Some(v);
        } else if let (Tool::Conv, Some(v)) = (tool, value_of(b"--into")) {
            let Some(v) = v else { return Cli::Usage };
            into = Some(v);
        } else if let (Tool::Conv, Some(v)) = (tool, value_of(b"--dict")) {
            let Some(v) = v else { return Cli::Usage };
            dict = Some(v);
        } else if let (Tool::Conv, Some(v)) = (tool, value_of(b"--data-dir")) {
            let Some(v) = v else { return Cli::Usage };
            data_dir = Some(v);
        } else if let (Tool::Dump | Tool::Conv, Some(v)) = (tool, value_of(b"--file")) {
            let Some(v) = v else { return Cli::Usage };
            name = Some(v);
        } else if tool == Tool::Conv && a == b"--merge-nfc-equal" {
            merge_nfc = true;
        } else if tool == Tool::Conv && a == b"--dry-run" {
            dry_run = true;
        } else if tool == Tool::Conv && a == b"--json" {
            json = true;
        } else if tool == Tool::Dump && a == b"--catalog" {
            catalog = true;
        } else if tool == Tool::Dump && a == b"--sd" {
            sd = true;
        } else {
            return Cli::Usage;
        }
    }
    match tool {
        // --dry-run and --json are about a dictionary's report: without --dict there is none.
        Tool::Conv if (dry_run || json) && dict.is_none() => Cli::Usage,
        Tool::Conv if into.is_some() => match <[Vec<u8>; 1]>::try_from(paths) {
            Ok([source]) => Cli::ConvInto { from, source, into: into.unwrap_or_default(), name, key_file, dict, data_dir, merge_nfc, dry_run, json },
            Err(_) => Cli::Usage,
        },
        Tool::Conv if data_dir.is_some() => Cli::Usage,
        Tool::Conv if dry_run && paths.len() == 1 => {
            let source = paths.remove(0);
            Cli::Conv { from, source, target: Vec::new(), name, key_file, merge_nfc, dict, dry_run, json }
        }
        Tool::Conv if name.is_some() && !dry_run => Cli::Usage,
        Tool::Conv => match <[Vec<u8>; 2]>::try_from(paths) {
            Ok([source, target]) => Cli::Conv { from, source, target, name, key_file, merge_nfc, dict, dry_run, json },
            Err(_) => Cli::Usage,
        },
        Tool::Dump => {
            if from_given && !sd {
                return Cli::Usage;
            }
            if sd && name.is_some() || catalog && (sd || name.is_some() || from_given) {
                return Cli::Usage;
            }
            match <[Vec<u8>; 1]>::try_from(paths) {
                Ok([file]) => Cli::Dump { sd, catalog, from, file, key_file, name },
                Err(_) => Cli::Usage,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<Vec<u8>> {
        v.iter().map(|s| s.as_bytes().to_vec()).collect()
    }

    #[test]
    fn conv_forms() {
        let c = parse(Tool::Conv, &a(&["--from=latin1", "s", "t"]));
        assert_eq!(
            c,
            Cli::Conv {
                from: Encoding::Latin1,
                source: b"s".to_vec(),
                target: b"t".to_vec(),
                name: None,
                key_file: None,
                merge_nfc: false,
                dict: None,
                dry_run: false,
                json: false
            }
        );
        // the dictionary's flags: --dry-run and --json need --dict; a dry run may name no target
        assert_eq!(parse(Tool::Conv, &a(&["--dry-run", "s"])), Cli::Usage);
        assert_eq!(parse(Tool::Conv, &a(&["--json", "s", "t"])), Cli::Usage);
        assert!(matches!(parse(Tool::Conv, &a(&["--dict", "d", "--dry-run", "s"])), Cli::Conv { json: false, dry_run: true, .. }));
        assert!(matches!(parse(Tool::Conv, &a(&["--dict", "d", "--dry-run", "--json", "--file", "n", "s"])), Cli::Conv { json: true, name: Some(_), target, .. } if target.is_empty()));
        assert!(matches!(parse(Tool::Conv, &a(&["--dict", "d", "--dry-run", "s", "--into", "db"])), Cli::ConvInto { dry_run: true, .. }));
        assert!(matches!(parse(Tool::Conv, &a(&["--dict", "d", "s", "t"])), Cli::Conv { dict: Some(_), dry_run: false, .. }));
        assert_eq!(parse(Tool::Conv, &a(&["--dict", "d", "s"])), Cli::Usage, "one path without a dry run is not a command");
        assert_eq!(parse(Tool::Dump, &a(&["--dry-run", "db"])), Cli::Usage);
        // the flag that allows NFC-equal ids to merge: conv only, and it takes no value
        assert!(matches!(parse(Tool::Conv, &a(&["--merge-nfc-equal", "s", "t"])), Cli::Conv { merge_nfc: true, .. }));
        assert!(matches!(parse(Tool::Conv, &a(&["--merge-nfc-equal", "s", "--into", "db"])), Cli::ConvInto { merge_nfc: true, .. }));
        assert!(matches!(parse(Tool::Conv, &a(&["s", "--into", "db"])), Cli::ConvInto { merge_nfc: false, .. }));
        assert_eq!(parse(Tool::Dump, &a(&["--merge-nfc-equal", "db"])), Cli::Usage);
        assert_eq!(parse(Tool::Conv, &a(&["--merge-nfc-equal=1", "s", "t"])), Cli::Usage);
        assert!(matches!(
            parse(Tool::Conv, &a(&["--key-file=k", "s", "t"])),
            Cli::Conv { key_file: Some(k), .. } if k == b"k"
        ));
        assert_eq!(parse(Tool::Conv, &a(&["--key-file"])), Cli::Usage);
        assert_eq!(parse(Tool::Conv, &a(&["--file", "x", "s", "t"])), Cli::Usage);
        assert_eq!(parse(Tool::Conv, &a(&["s"])), Cli::Usage);
        assert_eq!(parse(Tool::Conv, &a(&["--from"])), Cli::Usage);
        assert_eq!(parse(Tool::Conv, &a(&["--sd", "s", "t"])), Cli::Usage);
        assert_eq!(parse(Tool::Conv, &a(&["--group-size", "4", "s", "t"])), Cli::Usage);
        assert!(matches!(parse(Tool::Conv, &a(&["--from", "UTF8", "s", "t"])), Cli::Message(_)));
    }

    #[test]
    fn double_dash() {
        let c = parse(Tool::Conv, &a(&["--", "-p", "t"]));
        assert!(matches!(c, Cli::Conv { .. }));
    }

    #[test]
    fn dump_forms() {
        assert_eq!(parse(Tool::Dump, &a(&["--from", "latin1", "f"])), Cli::Usage);
        assert!(matches!(parse(Tool::Dump, &a(&["--sd", "--from", "latin1", "f"])), Cli::Dump { sd: true, .. }));
        assert_eq!(parse(Tool::Dump, &a(&["--group-size", "4", "f"])), Cli::Usage);
        assert!(matches!(parse(Tool::Dump, &a(&["--catalog", "db"])), Cli::Dump { catalog: true, .. }));
        assert_eq!(parse(Tool::Dump, &a(&["--catalog", "--sd", "db"])), Cli::Usage);
        assert_eq!(parse(Tool::Dump, &a(&["--catalog", "--file", "x", "db"])), Cli::Usage);
        assert_eq!(parse(Tool::Dump, &a(&["--help"])), Cli::Help);
        assert!(matches!(
            parse(Tool::Dump, &a(&["--key-file", "k", "--file", "n", "db"])),
            Cli::Dump { sd: false, key_file: Some(_), name: Some(_), .. }
        ));
        assert_eq!(parse(Tool::Dump, &a(&["--sd", "--file", "n", "f"])), Cli::Usage);
    }
}
