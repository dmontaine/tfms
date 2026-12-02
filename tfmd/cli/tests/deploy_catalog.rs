// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Names decision 18 (2 Dec 2026): `project check DIR --db DB`, `project deploy DIR --db DB` and `deployment promote N` compile each
//! program against the catalog the deployment will leave live - the same one `tfmd basic run --db` compiles against.  `o.status`
//! on a described file deploys and promotes; `o<2>`, a misspelt field and day arithmetic on a date are refused with the run's codes,
//! and a refused deploy stores nothing, not even a candidate.  `project check DIR` without `--db` is unchanged.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn tfmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tfmd"))
}

fn run(args: &[&str], dir: &Path, key: &Path) -> (i32, String, String) {
    let o = tfmd().args(args).arg("--data-dir").arg(dir).arg("--key-file").arg(key).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

struct Fx {
    dir: PathBuf,
    data: PathBuf,
    key: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Fx {
    fn new(tag: &str) -> Fx {
        let dir = PathBuf::from(format!("{}/tfmd-dc-{}-{}", std::env::temp_dir().display(), tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let key = dir.join("master.key");
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
        f.write_all(format!("{}\n", "cd".repeat(32)).as_bytes()).unwrap();
        drop(f);
        let fx = Fx { data: dir.join("data"), key, dir };
        fx.ok(&["user", "add", "boss", "--admin", "--generate-password"]);
        fx.ok(&["db", "create", "shop"]);
        fx.ok(&["catalog", "define", "orders", "--db", "shop"]);
        fx.ok(&["catalog", "field", "orders", "order_date", "--db", "shop", "--type", "date", "--pos", "1"]);
        fx.ok(&["catalog", "field", "orders", "status", "--db", "shop", "--type", "text", "--pos", "2"]);
        fx.ok(&["catalog", "field", "orders", "amount", "--db", "shop", "--type", "number(2)", "--pos", "3"]);
        fx
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        run(args, &self.data, &self.key)
    }

    fn ok(&self, args: &[&str]) -> (String, String) {
        let (c, o, e) = self.run(args);
        assert_eq!(c, 0, "{:?}: {}{}", args, o, e);
        (o, e)
    }

    /// A project folder with one program and NO files/.
    fn project(&self, name: &str, body: &str) -> String {
        let p = self.dir.join(name);
        std::fs::create_dir_all(p.join("programs")).unwrap();
        std::fs::write(p.join("programs/one.bas"), body).unwrap();
        p.to_str().unwrap().to_string()
    }
}

const GOOD: &str = "o = read(orders, 'O1')\nprint o.status\n";

#[test]
fn a_field_read_by_name_checks_deploys_and_promotes() {
    let fx = Fx::new("good");
    let p = fx.project("good", GOOD);
    let (_, e) = fx.ok(&["project", "check", &p, "--db", "shop"]);
    assert!(e.is_empty(), "no diagnostics: {}", e);
    // a candidate first, then promoted by number
    let (o, _) = fx.ok(&["project", "deploy", &p, "--db", "shop"]);
    assert!(o.contains("deployed version 1"), "{}", o);
    let (o, _) = fx.ok(&["deployment", "promote", "1", "--db", "shop"]);
    assert!(o.contains("version 1 is live"), "{}", o);
    // and straight to live
    let (o, _) = fx.ok(&["project", "deploy", &p, "--db", "shop", "--promote"]);
    assert!(o.contains("deployed version 2"), "{}", o);
}

#[test]
fn a_program_the_run_refuses_is_refused_by_check_and_deploy_and_nothing_is_stored() {
    let fx = Fx::new("bad");
    for (body, code) in [("o = read(orders, 'O1')\nprint o<2>\n", "B0222"), ("o = read(orders, 'O1')\nprint o.stauts\n", "B0222"), ("o = read(orders, 'O1')\nprint o.order_date + 7\n", "B0225")] {
        let p = fx.project("bad", body);
        let (c, o, e) = fx.run(&["project", "check", &p, "--db", "shop"]);
        assert_eq!(c, 1, "check {}: {}{}", body, o, e);
        assert!(e.contains(code), "check {} names {}: {}", body, code, e);
        // the run says the same
        let (rc, _, re) = fx.run(&["basic", "run", &format!("{}/programs/one.bas", p), "--db", "shop"]);
        assert_ne!(rc, 0);
        assert!(re.contains(code), "run {} names {}: {}", body, code, re);
        for flags in [&["--promote"][..], &[][..]] {
            let mut a = vec!["project", "deploy", p.as_str(), "--db", "shop"];
            a.extend_from_slice(flags);
            let (c, o, e) = fx.run(&a);
            assert_ne!(c, 0, "deploy {:?} {}: {}{}", flags, body, o, e);
            assert!(e.contains(code), "deploy {} names {}: {}", body, code, e);
        }
    }
    // nothing was stored, not even a candidate
    let (c, _, e) = fx.run(&["deployment", "promote", "1", "--db", "shop"]);
    assert_ne!(c, 0);
    assert!(e.contains("no version 1"), "{}", e);
}

#[test]
fn the_project_check_without_a_database_is_unchanged() {
    let fx = Fx::new("nodb");
    let p = fx.project("nodb", "o = read(orders, 'O1')\nprint o<2>\n");
    let (c, o, e) = fx.run(&["project", "check", &p]);
    assert_eq!(c, 0, "{}{}", o, e);
}

#[test]
fn a_file_the_project_declares_is_the_projects_over_the_databases() {
    let fx = Fx::new("decl");
    // `notes` is not in the database: the project declares it, and reads its field by name
    let p = fx.project("decl", "n = read(notes, 'N1')\nprint n.title\n");
    std::fs::create_dir_all(format!("{}/files", p)).unwrap();
    std::fs::write(format!("{}/files/notes.file.json", p), r#"{"tfmd":1,"fields":[{"name":"title","type":"text"}]}"#).unwrap();
    let (c, o, e) = fx.run(&["project", "check", &p, "--db", "shop"]);
    assert_eq!(c, 0, "{}{}", o, e);
}
