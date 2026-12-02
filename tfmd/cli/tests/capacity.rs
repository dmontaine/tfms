// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd capacity` and the derived settings on the command line, with no server running (the shell reads its own machine and says so;
//! `cleanroom/shared/selfconfig-names.md` rows 1-9, 14, 27-31, 58): the forms of the command, `measure`, and `settings show` / `set` /
//! `reset` of `heavy_slots`, `http_workers` and `http_wait_queue`.

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};
use text::json::{self, Json};

const BIN: &str = env!("CARGO_BIN_EXE_tfmd");
static N: AtomicU32 = AtomicU32::new(0);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("capacity-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        let me = Dir(d);
        let o = me.run(&["db", "create", "main"]);
        assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
        std::fs::write(me.0.join("pw"), "correct-horse-battery\n").unwrap();
        me.ok(&["user", "add", "ann", "--admin", "--password-file", me.0.join("pw").to_str().unwrap()]);
        me
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(BIN).args(args).arg("--data-dir").arg(&self.0).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert_eq!(o.status.code(), Some(0), "{:?}: {}{}", args, String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into_owned()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn get<'a>(j: &'a Json, k: &str) -> &'a Json {
    match j {
        Json::Obj(v) => v.iter().find(|(n, _)| n == k).map(|(_, v)| v).unwrap_or_else(|| panic!("no member {}", k)),
        _ => panic!("not an object"),
    }
}

#[test]
fn rows_1_5_14_the_shell_reads_its_own_machine_and_says_so() {
    let d = Dir::new();
    let t = d.ok(&["capacity"]);
    assert!(t.contains("as this shell sees it") && t.contains(" CPUs") && t.contains("GiB") && t.contains("Heavy work at once"), "{}", t);
    // --explain: each derived value with its rule and inputs, and what the divisor stands for
    let t = d.ok(&["capacity", "--explain"]);
    for n in ["heavy_slots", "http_workers", "http_wait_queue"] {
        assert!(t.contains(&format!("{} = ", n)), "{} in {}", n, t);
    }
    assert!(t.contains("rule: max(4 x cpus, 16)") && t.contains("inputs: cpus = ") && t.contains("256 MiB"), "{}", t);
    // --format json: the four members, source `shell`
    let j = json::parse(&d.ok(&["capacity", "--format", "json"])).unwrap();
    assert_eq!(get(&j, "source"), &Json::Str("shell".into()));
    for k in ["machine", "derived", "estimate"] {
        get(&j, k);
    }
    for n in ["heavy_slots", "http_workers", "http_wait_queue"] {
        let e = get(get(&j, "derived"), n);
        assert_eq!(get(e, "source"), &Json::Str("auto".into()));
    }
    // rows 3-4: another format word and --json are usage (exit 2)
    for args in [&["capacity", "--format", "xml"][..], &["capacity", "--json"], &["capacity", "nonsense"]] {
        assert_eq!(d.run(args).status.code(), Some(2), "{:?}", args);
    }
    assert!(String::from_utf8_lossy(&d.run(&["capacity", "--json"]).stderr).contains("--format json"));
}

#[test]
fn row_2_measure_measures_a_commit_and_a_run_and_the_estimate_follows() {
    let d = Dir::new();
    let t0 = std::time::Instant::now();
    let t = d.ok(&["capacity", "measure"]);
    assert!(t.contains("a durable write takes") && t.contains("BASIC run at its limit"), "{}", t);
    assert!(t0.elapsed() < std::time::Duration::from_secs(120));
    let j = json::parse(&d.ok(&["capacity", "--format", "json"])).unwrap();
    let m = get(&j, "machine");
    assert!(matches!(get(m, "measured_at"), Json::Str(_)), "{}", j.to_text());
    assert!(matches!(get(get(m, "disk"), "commit_median_seconds"), Json::Num(_)));
    let people = get(get(&j, "estimate"), "people_at_once");
    let (Json::Num(lo), Json::Num(hi)) = (get(people, "low"), get(people, "high")) else { panic!("{}", j.to_text()) };
    assert!(lo.parse::<u64>().unwrap() <= hi.parse::<u64>().unwrap());
    assert_eq!(get(people, "basis"), &Json::Str("synthetic".into()));
    // nothing is left of the scratch file
    assert!(std::fs::read_dir(&d.0).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().starts_with(".capacity-measure")));
}

#[test]
fn rows_6_9_58_the_derived_settings_are_shown_with_their_rule_pinned_and_returned_to_auto() {
    let d = Dir::new();
    // row 8-9: at auto the line says its value and its rule
    let one = d.ok(&["settings", "show", "heavy_slots"]);
    assert!(one.starts_with("  heavy_slots = auto (= ") && one.contains("fits"), "{}", one);
    assert!(d.ok(&["settings", "show"]).contains("  http_workers = auto (= "));
    // row 6: a pin, audited as `NAME NEW (was auto)`; `auto` removes it exactly as `reset` does
    let t = d.ok(&["settings", "set", "heavy_slots", "1"]);
    assert!(t.starts_with("heavy_slots: auto (delivered) -> 1"), "{}", t);
    assert_eq!(d.ok(&["settings", "show", "heavy_slots"]).trim_end(), "  heavy_slots = 1");
    assert!(d.ok(&["settings", "set", "heavy_slots", "auto"]).contains("-> auto (delivered)"));
    assert!(d.ok(&["settings", "show", "heavy_slots"]).contains("= auto (= "));
    d.ok(&["settings", "set", "heavy_slots", "2"]);
    assert!(d.ok(&["settings", "reset", "heavy_slots"]).contains("-> auto (delivered)"));
    // row 7: the workers and the queue are accepted at once and used at the next start
    assert!(d.ok(&["settings", "set", "http_workers", "20"]).contains("takes effect at restart"));
    assert!(d.ok(&["settings", "set", "http_wait_queue", "100"]).contains("takes effect at restart"));
    assert_eq!(d.ok(&["settings", "show", "http_wait_queue"]).trim_end(), "  http_wait_queue = 100");
    // the capacity now says the pins: the workers 20, and the queue is not four times them any more
    let j = json::parse(&d.ok(&["capacity", "--format", "json"])).unwrap();
    let w = get(get(&j, "derived"), "http_workers");
    assert_eq!((get(w, "value"), get(w, "source")), (&Json::Num("20".into()), &Json::Str("pinned".into())));
    d.ok(&["settings", "reset", "http_workers"]);
    d.ok(&["settings", "reset", "http_wait_queue"]);
    // row 57: a value outside the range, or not a count, is refused (exit 1)
    for v in ["0", "-1", "1.5", "lots", "257"] {
        let o = d.run(&["settings", "set", "heavy_slots", v]);
        assert_eq!(o.status.code(), Some(1), "{}: {}", v, String::from_utf8_lossy(&o.stderr));
    }
    // row 58 / N17: the old names are refused, naming the new
    for (old, new) in [("max_parallel_runs", "heavy_slots"), ("wait_queue", "http_wait_queue")] {
        let o = d.run(&["settings", "set", old, "3"]);
        assert_eq!(o.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&o.stderr).contains(&format!("{} is now {}", old, new)), "{}", String::from_utf8_lossy(&o.stderr));
    }
    // row 59: these are not settings
    for n in ["parallel_writers", "mmap_size", "memory_budget_bytes", "page_cache_bytes"] {
        assert_eq!(d.run(&["settings", "set", n, "3"]).status.code(), Some(1), "{}", n);
    }
}

#[test]
fn rows_112_117_the_two_residents_settings_and_the_residents_lines_of_explain() {
    // self-configuration 2b: the two derived settings are shown at auto with their rule, pinned in plain digits, refused outside their range,
    // and `--explain` says what lives in memory and what bounds each (one line a resident; sessions has no server-wide bound)
    let d = Dir::new();
    for n in ["http_body_allowance", "query_held_cells"] {
        let one = d.ok(&["settings", "show", n]);
        assert!(one.starts_with(&format!("  {} = auto (= ", n)) && one.contains("residents_share_bytes"), "{}", one);
    }
    let t = d.ok(&["capacity", "--explain"]);
    for n in ["http_body_allowance = ", "query_held_cells = ", "\nrequest_bodies: ", "\nheld_cells: ", "\nevent_streams: 256 streams (http.streams)\n", "\nheavy_runs: "] {
        assert!(t.contains(n), "{:?} in {}", n, t);
    }
    assert!(t.contains("\nsessions: none (no server-wide bound; 200 a person)\n"), "{}", t);
    assert!(!d.ok(&["capacity"]).contains("request_bodies"), "the lines are for --explain");
    // a pin is plain digits; the capacity document shows it pinned and the residents follow it
    assert!(d.ok(&["settings", "set", "http_body_allowance", "4194304"]).contains("-> 4194304"));
    assert_eq!(d.ok(&["settings", "show", "http_body_allowance"]).trim_end(), "  http_body_allowance = 4194304");
    d.ok(&["settings", "set", "query_held_cells", "5000"]);
    let j = json::parse(&d.ok(&["capacity", "--format", "json"])).unwrap();
    let der = get(&j, "derived");
    assert_eq!((get(get(der, "http_body_allowance"), "value"), get(get(der, "http_body_allowance"), "source")), (&Json::Num("4194304".into()), &Json::Str("pinned".into())));
    assert_eq!(get(get(der, "query_held_cells"), "value"), &Json::Num("5000".into()));
    let Json::Arr(res) = get(&j, "residents") else { panic!("a list") };
    assert_eq!(get(&res[0], "bound"), &Json::Num("4194304".into()));
    assert_eq!(get(&res[1], "bound"), &Json::Num("5000".into()));
    assert_eq!(get(&res[3], "bound"), &Json::Null);
    // outside the range (row 112, 113): refused, exit 1; `auto` and `reset` return them
    for (n, v) in [("http_body_allowance", "1048575"), ("http_body_allowance", "68719476737"), ("query_held_cells", "999"), ("query_held_cells", "100000001"), ("query_held_cells", "lots")] {
        assert_eq!(d.run(&["settings", "set", n, v]).status.code(), Some(1), "{} {}", n, v);
    }
    assert!(d.ok(&["settings", "set", "http_body_allowance", "auto"]).contains("-> auto (delivered)"));
    assert!(d.ok(&["settings", "reset", "query_held_cells"]).contains("-> auto (delivered)"));
    assert!(d.ok(&["settings", "show", "query_held_cells"]).contains("= auto (= "));
}

#[test]
fn rows_10_65_68_the_limits_json_gives_the_rows_of_the_sizing_their_value_here() {
    let d = Dir::new();
    let j = json::parse(&d.ok(&["limits", "--format", "json"])).unwrap();
    let Json::Arr(rows) = get(&j, "limits") else { panic!("a list") };
    let row = |id: &str| rows.iter().find(|r| get(r, "id") == &Json::Str(id.into())).unwrap_or_else(|| panic!("no row {}", id));
    for (id, setting) in [("http.workers", "http_workers"), ("http.queue", "http_wait_queue"), ("run.heavy_slots", "heavy_slots")] {
        let r = row(id);
        let s = get(r, "source");
        assert_eq!((get(s, "kind"), get(s, "setting")), (&Json::Str("auto".into()), &Json::Str(setting.into())), "{}", id);
        assert!(matches!(get(r, "value"), Json::Num(_)), "{}: its value here", id);
    }
    let (Json::Num(w), Json::Num(q)) = (get(row("http.workers"), "value"), get(row("http.queue"), "value")) else { panic!() };
    assert_eq!(q.parse::<u64>().unwrap(), 4 * w.parse::<u64>().unwrap());
    // the fixed rows are the same everywhere
    assert_eq!(get(row("run.light_memory"), "value"), &Json::Num("33554432".into()));
    assert_eq!(get(get(row("run.light_memory"), "source"), "kind"), &Json::Str("constant".into()));
}
