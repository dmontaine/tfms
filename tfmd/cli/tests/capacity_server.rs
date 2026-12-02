// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd capacity` with a server running (`cleanroom/shared/selfconfig-names.md` rows 1, 14, 40; fix round 1 items 1-4): the command goes through
//! the administration socket and prints the SERVER's document (`source` `server`), with the same derived values as `GET /system/capacity`;
//! `capacity measure` stores the commit times as seconds (never rounded to 0); a pin above what memory allows is held to what memory allows,
//! worked out from the inputs the document shows; the text form says what limits the people at once.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use text::json::{self, Json};

fn tfmd() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tfmd"));
    c.env_remove("TFMD_MASTER_KEY_FILE").env_remove("CREDENTIALS_DIRECTORY");
    c
}

struct Fx {
    dir: PathBuf,
    data: PathBuf,
    key: PathBuf,
    server: Option<Child>,
}

impl Drop for Fx {
    fn drop(&mut self) {
        if let Some(mut c) = self.server.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Fx {
    fn new(tag: &str) -> Fx {
        let dir = PathBuf::from(format!("/home/don/vs/capsrv-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let key = dir.join("master.key");
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key).unwrap();
        f.write_all(format!("{}\n", "ab".repeat(32)).as_bytes()).unwrap();
        drop(f);
        let fx = Fx { data: dir.join("data"), key, dir, server: None };
        let o = tfmd().args(["db", "create", "main"]).arg("--data-dir").arg(&fx.data).arg("--key-file").arg(&fx.key).output().unwrap();
        assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
        let o = tfmd().args(["user", "add", "admin1", "--admin", "--generate-password"]).arg("--data-dir").arg(&fx.data).arg("--key-file").arg(&fx.key).output().unwrap();
        assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
        fx
    }

    fn start(&mut self) {
        let sock = self.dir.join("tfmd.sock");
        let mut child = tfmd().args(["serve", "--port", "0", "--socket"]).arg(&sock).arg("--data-dir").arg(&self.data).arg("--key-file").arg(&self.key).stderr(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let mut err = BufReader::new(child.stderr.take().unwrap());
        let t0 = Instant::now();
        loop {
            let mut l = String::new();
            if err.read_line(&mut l).unwrap() == 0 || t0.elapsed() > Duration::from_secs(30) {
                panic!("tfmd serve did not start");
            }
            if l.contains("\"msg\":\"listening\"") {
                break;
            }
        }
        std::mem::forget(err);
        self.server = Some(child);
    }

    /// With NO key file: only a running server can answer.
    fn running(&self, args: &[&str]) -> (i32, String, String) {
        let o = tfmd().args(args).arg("--data-dir").arg(&self.data).output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    }

    fn ok(&self, args: &[&str]) -> String {
        let r = self.running(args);
        assert_eq!(r.0, 0, "{:?}: {}{}", args, r.1, r.2);
        r.1
    }
}

fn get<'a>(j: &'a Json, k: &str) -> &'a Json {
    match j {
        Json::Obj(v) => v.iter().find(|(n, _)| n == k).map(|(_, v)| v).unwrap_or_else(|| panic!("no member {} in {}", k, j.to_text())),
        _ => panic!("not an object: {}", j.to_text()),
    }
}

fn num(j: &Json, k: &str) -> f64 {
    match get(j, k) {
        Json::Num(n) => n.parse().unwrap(),
        o => panic!("{} is not a number: {}", k, o.to_text()),
    }
}

#[test]
fn item_2_with_a_server_running_the_command_prints_the_servers_document() {
    let mut fx = Fx::new("srv");
    fx.start();
    let j = json::parse(&fx.ok(&["capacity", "--format", "json"])).unwrap();
    assert_eq!(get(&j, "source"), &Json::Str("server".into()), "{}", j.to_text());
    let t = fx.ok(&["capacity"]);
    assert!(!t.contains("as this shell sees it") && t.contains("Heavy work at once"), "{}", t);
    // the settings line is the server's too: the same value as the document
    let slots = num(get(get(&j, "derived"), "heavy_slots"), "value") as u64;
    let line = fx.ok(&["settings", "show", "heavy_slots"]);
    assert!(line.contains(&format!("(= {}:", slots)), "{} / {}", line, slots);
}

#[test]
fn items_1_and_3_measure_stores_seconds_and_the_text_says_what_limits_the_people() {
    let mut fx = Fx::new("msr");
    fx.start();
    let t = fx.ok(&["capacity"]);
    assert!(t.contains("limited by"), "before measuring the line still says what it waits for: {}", t);
    let out = fx.ok(&["capacity", "measure"]);
    assert!(out.contains("measured"), "{}", out);
    let j = json::parse(&fx.ok(&["capacity", "--format", "json"])).unwrap();
    let m = get(&j, "machine");
    let disk = get(m, "disk");
    let (median, p99) = (num(disk, "commit_median_seconds"), num(disk, "commit_p99_seconds"));
    assert!(median > 0.0 && p99 >= median && median < 5.0, "median {} p99 {} in {}", median, p99, disk.to_text());
    assert!(matches!(get(m, "measured_at"), Json::Str(_)));
    let saves = get(get(&j, "estimate"), "saves_per_second");
    let high = match saves {
        Json::Num(n) => n.parse::<f64>().unwrap(),
        o => num(o, "high"),
    };
    assert!(high > 0.4 / median && high <= 2.0 / median * 1.01, "saves {} for median {}", high, median);
    let t = fx.ok(&["capacity"]);
    assert!(t.to_lowercase().contains("people at once") && t.contains("limited by") && t.contains("Heavy work at once"), "{}", t);
}

#[test]
fn item_4_a_pin_held_by_memory_is_held_to_what_the_shown_inputs_give() {
    let mut fx = Fx::new("pin");
    fx.start();
    fx.ok(&["settings", "set", "heavy_slots", "256"]);
    let j = json::parse(&fx.ok(&["capacity", "--format", "json"])).unwrap();
    let e = get(get(&j, "derived"), "heavy_slots");
    let i = get(e, "inputs");
    let fits = (num(i, "heavy_share_bytes") / num(i, "run_cost_bytes")).floor().max(1.0);
    assert_eq!(num(e, "value"), fits, "{}", e.to_text());
    assert_eq!(num(e, "pinned"), 256.0);
    assert_eq!(num(e, "held_to"), fits);
    assert_eq!(get(e, "held_by"), &Json::Str("memory".into()));
}
