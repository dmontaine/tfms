// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Self-configuration stage 1: what tfmd measures of the machine it runs on, the values it works out from it, and the document that
//! shows both (`cleanroom/shared/selfconfig-names.md` rows 13-40).  Everything is read from the files the kernel provides
//! (`/proc`, `/sys/fs/cgroup`); nothing here changes anything.  The pure parts take the text of a file, so tests need no machine.

use auth::jx;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use text::json::{self, Json};

/// The system and the reverse proxy: taken off the heavy share only when the machine's memory (not a cgroup's) is the limit (names row 99).
pub const SYSTEM_AND_CADDY_BYTES: u64 = 512 << 20;
/// What a heavy run is taken to cost until `tfmd capacity measure` has measured one on this machine: a run at its 256 MiB limit holds
/// values of that size and the VM and the allocator hold more beside them.
pub const DEFAULT_RUN_COST_BYTES: u64 = 384 << 20;
const BASELINE_MIN: u64 = 16 << 20;
const BASELINE_MAX: u64 = 512 << 20;

/// What the machine is, as this process sees it.
#[derive(Clone, Debug)]
pub struct Machine {
    pub cpus: u64,
    /// The smallest of MemTotal and every `memory.max` / `memory.high` up the cgroup chain.
    pub memory_bytes: u64,
    /// True when MemTotal (and not a cgroup's limit) is the smallest.
    pub total_binds: bool,
    /// Free WITHOUT the page cache.
    pub memory_free_bytes: u64,
    pub open_files_limit: Option<u64>,
    /// `Some(None)`: unlimited.
    pub locked_memory_limit: Option<Option<u64>>,
    pub overcommit: Option<u64>,
    /// `(cpu_quota, memory_bytes)` of the limits that apply; None when no cgroup limit applies at all.
    pub cgroup: Option<(Option<f64>, Option<u64>)>,
    /// `some avg10` of the service's own cgroup: memory, cpu, io.
    pub pressure: [Option<f64>; 3],
    pub disk_kind: &'static str,
    pub fs_type: String,
    pub disk_size_bytes: Option<u64>,
    pub disk_free_bytes: Option<u64>,
    /// The limits could not be read (cgroup v1, or the files are not there): the numbers are the whole machine's.
    pub unreadable: bool,
    /// tfmd's own memory now, kept to 16-512 MiB: the baseline of the budget.
    pub baseline_bytes: u64,
}

/// What `tfmd capacity measure` found (kept in `capacity.json` in the data directory, outside the journaled store).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub measured_at: Option<String>,
    pub commit_median_seconds: Option<f64>,
    pub commit_p99_seconds: Option<f64>,
    pub run_cost_bytes: Option<u64>,
    pub conditions: Option<Json>,
}

impl Profile {
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join("capacity.json")
    }

    pub fn load(data_dir: &Path) -> Profile {
        let Ok(t) = std::fs::read_to_string(Profile::path(data_dir)) else { return Profile::default() };
        let Ok(j) = json::parse(&t) else { return Profile::default() };
        let f = |k: &str| match jx::Get::get(&j, k) {
            Some(Json::Num(n)) => n.parse::<f64>().ok(),
            _ => None,
        };
        Profile {
            measured_at: jx::Get::str(&j, "measured_at").map(str::to_string),
            commit_median_seconds: f("commit_median_seconds"),
            commit_p99_seconds: f("commit_p99_seconds"),
            run_cost_bytes: jx::Get::num(&j, "run_cost_bytes"),
            conditions: jx::Get::get(&j, "conditions").cloned(),
        }
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        let num = |v: Option<f64>| v.map_or(Json::Null, |x| Json::Num(format!("{:.9}", x)));
        let j = jx::obj(vec![
            ("measured_at", self.measured_at.as_deref().map_or(Json::Null, jx::s)),
            ("commit_median_seconds", num(self.commit_median_seconds)),
            ("commit_p99_seconds", num(self.commit_p99_seconds)),
            ("run_cost_bytes", self.run_cost_bytes.map_or(Json::Null, jx::n)),
            ("conditions", self.conditions.clone().unwrap_or(Json::Null)),
        ]);
        let p = Profile::path(data_dir);
        let tmp = data_dir.join("capacity.json.tmp");
        std::fs::write(&tmp, j.to_text()).and_then(|_| std::fs::rename(&tmp, &p)).map_err(|e| format!("{}: {}", p.display(), e))
    }

    pub fn run_cost(&self) -> u64 {
        self.run_cost_bytes.unwrap_or(DEFAULT_RUN_COST_BYTES).clamp(256 << 20, 1 << 30)
    }
}

// ---- parsing (pure) ----------------------------------------------------------------------------------

/// A cgroup limit file: a number, or `max` (none).
pub fn parse_limit(text: &str) -> Option<u64> {
    let t = text.trim();
    if t == "max" {
        return None;
    }
    t.parse().ok()
}

/// `cpu.max`: `QUOTA PERIOD` or `max PERIOD`; the quota as a number of CPUs (1.5), None for none.
pub fn parse_cpu_max(text: &str) -> Option<f64> {
    let mut it = text.split_whitespace();
    let (q, p) = (it.next()?, it.next().unwrap_or("100000"));
    if q == "max" {
        return None;
    }
    let (q, p): (f64, f64) = (q.parse().ok()?, p.parse().ok()?);
    (p > 0.0).then_some(q / p)
}

/// `memory.pressure`: the `avg10` of the `some` line.
pub fn parse_pressure(text: &str) -> Option<f64> {
    let line = text.lines().find(|l| l.starts_with("some"))?;
    line.split_whitespace().find_map(|w| w.strip_prefix("avg10=")).and_then(|v| v.parse().ok())
}

/// A `key value` line of `memory.stat` or `/proc/meminfo` (`MemTotal:  123 kB` is kilobytes: `scale` 1024).
pub fn parse_key(text: &str, key: &str, scale: u64) -> Option<u64> {
    text.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let k = it.next()?;
        if k.trim_end_matches(':') != key {
            return None;
        }
        it.next()?.parse::<u64>().ok().map(|v| v.saturating_mul(scale))
    })
}

/// The path of the cgroup (v2) of `/proc/self/cgroup`; None for v1 or unreadable.
pub fn parse_self_cgroup(text: &str) -> Option<String> {
    let line = text.lines().find(|l| l.starts_with("0::"))?;
    let p = line.trim_start_matches("0::").trim_end_matches(" (deleted)");
    Some(p.to_string())
}

/// The `Max locked memory` / `Max open files` row of `/proc/self/limits`: the soft limit, `Some(None)` for unlimited.
pub fn parse_limits_row(text: &str, row: &str) -> Option<Option<u64>> {
    let l = text.lines().find(|l| l.starts_with(row))?;
    let rest = l[row.len()..].trim();
    let soft = rest.split_whitespace().next()?;
    if soft == "unlimited" {
        return Some(None);
    }
    soft.parse().ok().map(Some)
}

/// The kind of file system a `statfs` type is.
pub fn fs_word(magic: i64) -> &'static str {
    match magic as u64 & 0xFFFF_FFFF {
        0xEF53 => "ext4",
        0x5846_5342 => "xfs",
        0x9123_683E => "btrfs",
        0x0102_1994 => "tmpfs",
        0x2FC1_2FC1 => "zfs",
        0x794C_7630 => "overlay",
        0x6969 => "nfs",
        0xFF53_4D42 => "cifs",
        0x517B => "smb",
        0x6573_5546 => "fuse",
        0x0000_F2F5 => "f2fs",
        0x01CD_0004 | 0x0000_9FA0 => "other",
        _ => "other",
    }
}

/// True for the file systems WAL is not safe on (names row 89).
pub fn network_fs(word: &str) -> bool {
    matches!(word, "nfs" | "cifs" | "smb" | "fuse")
}

// ---- reading the machine ------------------------------------------------------------------------------

fn read(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok()
}

/// From the cgroup of this process up to the root: its directory and each parent's.
fn cgroup_chain() -> Option<Vec<PathBuf>> {
    let own = parse_self_cgroup(&read(Path::new("/proc/self/cgroup"))?)?;
    let root = Path::new("/sys/fs/cgroup");
    root.join("cgroup.controllers").exists().then_some(())?;
    let mut dir = root.join(own.trim_start_matches('/'));
    let mut chain = Vec::new();
    loop {
        if !dir.starts_with(root) {
            break;
        }
        chain.push(dir.clone());
        if dir == root {
            break;
        }
        if !dir.pop() {
            break;
        }
    }
    (!chain.is_empty()).then_some(chain)
}

/// tfmd's own resident memory now, in bytes (`VmRSS`).
pub fn own_rss() -> u64 {
    read(Path::new("/proc/self/status")).and_then(|t| parse_key(&t, "VmRSS", 1024)).unwrap_or(BASELINE_MIN)
}

/// Reads the machine.  `data_dir` is where the disk is looked at.
pub fn read_machine(data_dir: &Path) -> Machine {
    let cpus = std::thread::available_parallelism().map(|n| n.get() as u64).unwrap_or(1).max(1);
    let meminfo = read(Path::new("/proc/meminfo")).unwrap_or_default();
    let mem_total = parse_key(&meminfo, "MemTotal", 1024).unwrap_or(1 << 30);
    let mem_avail = parse_key(&meminfo, "MemAvailable", 1024).unwrap_or(mem_total);
    let chain = cgroup_chain();
    let mut unreadable = chain.is_none();
    let mut cgroup_mem: Option<(u64, PathBuf)> = None;
    let mut cgroup_cpu: Option<f64> = None;
    if let Some(chain) = &chain {
        for d in chain {
            for f in ["memory.max", "memory.high"] {
                if let Some(l) = read(&d.join(f)).as_deref().and_then(parse_limit) {
                    if cgroup_mem.as_ref().is_none_or(|(m, _)| l < *m) {
                        cgroup_mem = Some((l, d.clone()));
                    }
                }
            }
            if let Some(q) = read(&d.join("cpu.max")).as_deref().and_then(parse_cpu_max) {
                cgroup_cpu = Some(cgroup_cpu.map_or(q, |c: f64| c.min(q)));
            }
        }
        if chain.iter().all(|d| !d.join("memory.max").exists()) && chain.len() > 1 {
            // a chain with no memory controller anywhere: the files are not there to read
            unreadable = true;
        }
    }
    let total_binds = cgroup_mem.as_ref().is_none_or(|(m, _)| *m >= mem_total);
    let memory_bytes = cgroup_mem.as_ref().map_or(mem_total, |(m, _)| (*m).min(mem_total));
    let free = match &cgroup_mem {
        Some((limit, d)) if *limit < mem_total => {
            let cur = read(&d.join("memory.current")).and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0);
            let stat = read(&d.join("memory.stat")).unwrap_or_default();
            let cache = parse_key(&stat, "active_file", 1).unwrap_or(0) + parse_key(&stat, "inactive_file", 1).unwrap_or(0);
            limit.saturating_sub(cur.saturating_sub(cache)).min(mem_avail)
        }
        _ => mem_avail,
    };
    let own = chain.as_ref().and_then(|c| c.first().cloned());
    let pressure = |f: &str| own.as_ref().and_then(|d| read(&d.join(f))).as_deref().and_then(parse_pressure);
    let limits_text = read(Path::new("/proc/self/limits")).unwrap_or_default();
    let fs = oslayer::fs_type(data_dir).map(fs_word).unwrap_or("other");
    let kind = match fs {
        "tmpfs" | "overlay" | "fuse" => "virtual",
        _ => "unknown",
    };
    let baseline = own_rss().clamp(BASELINE_MIN, BASELINE_MAX);
    Machine {
        cpus,
        memory_bytes,
        total_binds,
        memory_free_bytes: free,
        open_files_limit: parse_limits_row(&limits_text, "Max open files").and_then(|v| v),
        locked_memory_limit: parse_limits_row(&limits_text, "Max locked memory"),
        overcommit: read(Path::new("/proc/sys/vm/overcommit_memory")).and_then(|t| t.trim().parse().ok()),
        cgroup: (cgroup_mem.as_ref().is_some_and(|(m, _)| *m < mem_total) || cgroup_cpu.is_some()).then(|| (cgroup_cpu, cgroup_mem.as_ref().filter(|(m, _)| *m < mem_total).map(|(m, _)| *m))),
        pressure: [pressure("memory.pressure"), pressure("cpu.pressure"), pressure("io.pressure")],
        disk_kind: kind,
        fs_type: fs.to_string(),
        disk_size_bytes: oslayer::total_bytes(data_dir),
        disk_free_bytes: oslayer::free_bytes(data_dir),
        unreadable,
        baseline_bytes: baseline,
    }
}

// ---- measuring --------------------------------------------------------------------------------------------

/// A BASIC run at its limit: four strings of 62,000,000 bytes (236 MiB of values, under the 256 MiB limit), all touched.
const RUN_AT_LIMIT: &str = "a = space(62000000)\nb = space(62000000)\nc = space(62000000)\nd = space(62000000)\nprint len(a) + len(b) + len(c) + len(d)\n";

fn peak_rss() -> u64 {
    read(Path::new("/proc/self/status")).and_then(|t| parse_key(&t, "VmHWM", 1024)).unwrap_or(0)
}

/// The most resident memory one BASIC run at its limit takes beyond what the process held before it (`VmHWM` after the peak is reset).
pub fn measure_run_cost() -> Result<u64, String> {
    use basic_compile::{compile, CompileOptions, Deployment};
    let c = compile("measure.bas", RUN_AT_LIMIT, &CompileOptions::default()).map_err(|ds| ds.iter().map(|d| d.text()).collect::<Vec<_>>().join("; "))?;
    let cfg = basic_vm::Config { limits: basic_vm::Limits { time: Some(Duration::from_secs(limits::RUN_SECONDS)), ..Default::default() }, api_run: true, ansi: false, ..Default::default() };
    // the peak is reset (writing 5 to clear_refs) so the number is this run's
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    let before = own_rss();
    let mut vm = basic_vm::Vm::new(cfg, Arc::new(Deployment::new()), Arc::new(c.program), Vec::new());
    vm.run().map_err(|e| format!("the run at its limit stopped: {}", e))?;
    let peak = peak_rss();
    drop(vm);
    oslayer::give_memory_back();
    Ok(peak.saturating_sub(before).max(256 << 20))
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[(((sorted.len() - 1) as f64) * p).round() as usize]
}

/// `tfmd capacity measure`: the time of a durable write (200 times, each a block written and synced to the disk of the data directory), and
/// the memory one BASIC run at its limit takes; recorded in `capacity.json` of the data directory.  A scratch file inside the data directory,
/// removed after.  (The random reads, the scan and the end-to-end API read and write of the design are not measured yet.)
pub fn measure(data_dir: &Path) -> Result<Profile, String> {
    use std::io::Write;
    let scratch = data_dir.join(format!(".capacity-measure-{}", std::process::id()));
    let mut times: Vec<f64> = Vec::with_capacity(200);
    let r = (|| -> Result<(), String> {
        let mut f = std::fs::OpenOptions::new().create(true).truncate(true).write(true).open(&scratch).map_err(|e| format!("{}: {}", scratch.display(), e))?;
        let block = vec![0x5Au8; 4096];
        for _ in 0..200 {
            let t = Instant::now();
            f.write_all(&block).and_then(|_| f.sync_data()).map_err(|e| format!("{}: {}", scratch.display(), e))?;
            times.push(t.elapsed().as_secs_f64());
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&scratch);
    r?;
    times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let (median, p99) = (percentile(&times, 0.5), percentile(&times, 0.99));
    let cost = measure_run_cost()?;
    let load = read(Path::new("/proc/loadavg")).and_then(|t| t.split_whitespace().next().and_then(|x| x.parse::<f64>().ok()));
    let steal = read(Path::new("/proc/stat")).and_then(|t| t.lines().next().and_then(|l| l.split_whitespace().nth(8).and_then(|x| x.parse::<u64>().ok())));
    let on_battery = std::fs::read_dir("/sys/class/power_supply").ok().and_then(|d| {
        d.filter_map(|e| e.ok()).find_map(|e| {
            let p = e.path();
            (read(&p.join("type")).is_some_and(|t| t.trim() == "Mains")).then(|| read(&p.join("online")).is_some_and(|o| o.trim() == "0"))
        })
    });
    let mut cond = vec![("load_1_minute", load.map_or(Json::Null, |x| Json::Num(format!("{}", x)))), ("steal_ticks", steal.map_or(Json::Null, jx::n))];
    cond.push(("on_battery", on_battery.map_or(Json::Null, jx::b)));
    if median < 0.0001 {
        cond.push(("note", jx::s("an implausibly fast commit: the disk may be acknowledging syncs it has not done")));
    }
    let p = Profile {
        measured_at: Some(http::timefmt::iso8601(http::timefmt::now_ms())),
        commit_median_seconds: Some(median),
        commit_p99_seconds: Some(p99),
        run_cost_bytes: Some(cost),
        conditions: Some(jx::obj(cond)),
    };
    p.save(data_dir)?;
    Ok(p)
}

// ---- the derived values ----------------------------------------------------------------------------------

/// The pins an administrator set: None is `auto`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pins {
    pub heavy_slots: Option<u64>,
    pub http_workers: Option<u64>,
    pub http_wait_queue: Option<u64>,
    pub http_body_allowance: Option<u64>,
    pub query_held_cells: Option<u64>,
}

impl Pins {
    /// The pins an administrator has set in the system database (None is `auto`).
    pub fn read(sys: &auth::System) -> Pins {
        Pins {
            heavy_slots: sys.system_value("heavy_slots").as_u64(),
            http_workers: sys.system_value("http_workers").as_u64(),
            http_wait_queue: sys.system_value("http_wait_queue").as_u64(),
            http_body_allowance: sys.system_value("http_body_allowance").as_u64(),
            query_held_cells: sys.system_value("query_held_cells").as_u64(),
        }
    }
}

/// One derived setting.
#[derive(Clone, Debug)]
pub struct Entry {
    pub value: u64,
    pub formula: String,
    pub inputs: Vec<(&'static str, u64)>,
    pub pinned: Option<u64>,
    /// `Some("memory")` when a pin above what memory allows was held to `value`.
    pub held_by: Option<&'static str>,
}

impl Entry {
    pub fn source(&self) -> &'static str {
        if self.pinned.is_some() {
            "pinned"
        } else {
            "auto"
        }
    }

    pub fn to_json(&self) -> Json {
        let mut v = vec![
            ("value", jx::n(self.value)),
            ("formula", jx::s(&self.formula)),
            ("inputs", jx::obj(self.inputs.iter().map(|(k, v)| (*k, jx::n(*v))).collect())),
            ("source", jx::s(self.source())),
        ];
        if let Some(by) = self.held_by {
            v.push(("pinned", jx::n(self.pinned.unwrap_or(0))));
            v.push(("held_to", jx::n(self.value)));
            v.push(("held_by", jx::s(by)));
        }
        jx::obj(v)
    }
}

#[derive(Clone, Debug)]
pub struct Derived {
    pub http_workers: Entry,
    pub http_wait_queue: Entry,
    pub heavy_slots: Entry,
    /// The bytes of request bodies over 1 MiB that may be in memory at once (2b names row 112).
    pub http_body_allowance: Entry,
    /// The cells of held query results and held tables, server-wide (2b names row 113).
    pub query_held_cells: Entry,
    /// Heavy requests waiting or running may hold at most half the workers (names row 104).
    pub heavy_bound: u64,
}

/// What a run costs: the divisor of the heavy share.
pub fn heavy_share(m: &Machine) -> u64 {
    let usable = m.memory_bytes.saturating_sub(m.baseline_bytes) / 2;
    if m.total_binds {
        usable.saturating_sub(SYSTEM_AND_CADDY_BYTES / 2)
    } else {
        usable
    }
}

/// The residents' share: a quarter of what memory leaves after tfmd's own (the 512 MiB for the system and Caddy off inside the brackets only
/// when the machine's memory binds), so half of `heavy_share` (2b names row 111, clarification (a)).
pub fn residents_share(m: &Machine) -> u64 {
    heavy_share(m) / 2
}

/// The slots memory allows, floor 1: `fits`.
pub fn fits(m: &Machine, run_cost: u64) -> u64 {
    heavy_share(m) / run_cost.max(1)
}

/// The value of `heavy_slots` at auto.
pub fn auto_slots(cpus: u64, fits: u64) -> u64 {
    cpus.min(fits).max(2u64.min(fits)).max(1)
}

pub fn derive(m: &Machine, run_cost: u64, pins: &Pins) -> Derived {
    let files = m.open_files_limit.unwrap_or(1024);
    let auto_workers = (m.cpus * 4).max(16).min(1024).min(files.saturating_sub(64).max(4));
    let (w_value, w_pin) = match pins.http_workers {
        Some(p) => (p, Some(p)),
        None => (auto_workers, None),
    };
    let http_workers = Entry {
        value: w_value,
        formula: "max(4 x cpus, 16), at most 1024 and under the open files limit".into(),
        inputs: vec![("cpus", m.cpus), ("open_files_limit", files)],
        pinned: w_pin,
        held_by: None,
    };
    let auto_queue = (w_value * 4).min(files.saturating_sub(64).max(16)).clamp(16, 65536);
    let (q_value, q_pin) = match pins.http_wait_queue {
        Some(p) => (p, Some(p)),
        None => (auto_queue, None),
    };
    let http_wait_queue = Entry { value: q_value, formula: "4 x http_workers, under the open files limit".into(), inputs: vec![("http_workers", w_value), ("open_files_limit", files)], pinned: q_pin, held_by: None };
    let share = heavy_share(m);
    let f = share / run_cost.max(1);
    let auto = auto_slots(m.cpus, f);
    let mem_cap = f.max(1);
    let (value, pinned, held_by) = match pins.heavy_slots {
        Some(p) if p > mem_cap => (mem_cap, Some(p), Some("memory")),
        Some(p) => (p, Some(p), None),
        None => (auto, None, None),
    };
    let heavy_slots = Entry {
        value,
        formula: "max(min(fits, cpus), min(2, fits), 1), where fits = floor(heavy_share_bytes / run_cost_bytes) and heavy_share_bytes = half of (memory_bytes - baseline_bytes)".into(),
        inputs: vec![("cpus", m.cpus), ("memory_bytes", m.memory_bytes), ("baseline_bytes", m.baseline_bytes), ("heavy_share_bytes", share), ("run_cost_bytes", run_cost)],
        pinned,
        held_by,
    };
    // the other residents of memory (2b): the share is split in half, request bodies and held cells
    let rs = residents_share(m);
    let share_inputs = |extra: Option<(&'static str, u64)>| {
        let mut v = vec![("memory_bytes", m.memory_bytes), ("baseline_bytes", m.baseline_bytes), ("residents_share_bytes", rs)];
        v.extend(extra);
        v
    };
    let body_auto = (rs / 2).max(limits::BODY_ALLOWANCE_MIN);
    let http_body_allowance = Entry {
        value: pins.http_body_allowance.unwrap_or(body_auto),
        formula: limits::BODY_ALLOWANCE_FORMULA.into(),
        inputs: share_inputs(None),
        pinned: pins.http_body_allowance,
        held_by: None,
    };
    let cells_auto = ((rs - rs / 2) / limits::HELD_CELL_BYTES).clamp(limits::HELD_CELLS_AUTO_MIN, limits::HELD_RESULT_CELLS as u64);
    let query_held_cells = Entry {
        value: pins.query_held_cells.unwrap_or(cells_auto),
        formula: limits::HELD_CELLS_FORMULA.into(),
        inputs: share_inputs(Some(("cell_bytes", limits::HELD_CELL_BYTES))),
        pinned: pins.query_held_cells,
        held_by: None,
    };
    Derived { heavy_bound: (w_value / 2).max(1), http_workers, http_wait_queue, heavy_slots, http_body_allowance, query_held_cells }
}

/// The residents of memory, each with its bound (2b names row 116), in this order.
pub fn residents(d: &Derived, run_cost: u64) -> Vec<(&'static str, Option<u64>, &'static str, String)> {
    vec![
        ("request_bodies", Some(d.http_body_allowance.value), "bytes", "http_body_allowance".to_string()),
        ("held_cells", Some(d.query_held_cells.value), "cells", "query_held_cells".to_string()),
        ("event_streams", Some(limits::HTTP_STREAMS as u64), "streams", "http.streams".to_string()),
        ("sessions", None, "sessions", format!("no server-wide bound; {} a person", limits::SESSIONS_PER_PERSON)),
        ("heavy_runs", Some(d.heavy_slots.value.saturating_mul(run_cost)), "bytes", "heavy_slots x run_cost_bytes".to_string()),
    ]
}

fn residents_json(d: &Derived, run_cost: u64) -> Json {
    Json::Arr(
        residents(d, run_cost)
            .into_iter()
            .map(|(name, bound, unit, source)| jx::obj(vec![("name", jx::s(name)), ("bound", opt_num(bound)), ("unit", jx::s(unit)), ("source", jx::s(&source))]))
            .collect(),
    )
}

// ---- the document ------------------------------------------------------------------------------------------

/// `x` to one significant figure, nearest - but never above `cap` (the bound that binds): where nearest would pass it, round down
/// (256 is 200, never 300).
fn one_figure(x: f64, cap: f64) -> u64 {
    if x < 1.0 {
        return 1;
    }
    let mag = 10f64.powi(x.log10().floor() as i32);
    let near = ((x / mag).round() * mag) as u64;
    if near as f64 > cap {
        ((x / mag).floor() * mag) as u64
    } else {
        near
    }
}

/// The estimate of names rows 34-39.  `people_at_once` is null before `measure`.
pub fn estimate(m: &Machine, d: &Derived, p: &Profile) -> Json {
    let Some(median) = p.commit_median_seconds.filter(|x| *x > 0.0) else {
        return jx::obj(vec![("people_at_once", Json::Null), ("heavy_at_once", jx::n(d.heavy_slots.value)), ("saves_per_second", Json::Null), ("days_until_disk_full", Json::Null)]);
    };
    // one writer per database: a save takes one durable commit, so about 1 / median a second (never more than 2 / median)
    let saves = 1.0 / median;
    // a synthetic person makes a request every three seconds, saves once in thirty seconds and runs a five-second heavy request once in twenty
    // minutes; a CPU serves about 200 requests a second
    let by_writer = saves * 30.0;
    let by_cpu = m.cpus as f64 * 200.0 * 3.0;
    let by_heavy = d.heavy_slots.value as f64 * 240.0;
    let by_streams = limits::HTTP_STREAMS as f64;
    let (bound, word) = [(by_cpu, "cpu"), (by_writer, "writer"), (by_heavy, "heavy_slots"), (by_streams, "event_streams")].into_iter().fold((f64::MAX, "cpu"), |a, b| if b.0 < a.0 { b } else { a });
    let (low, high) = (one_figure(bound * 0.6, bound), one_figure(bound, bound));
    jx::obj(vec![
        ("people_at_once", jx::obj(vec![("low", jx::n(low.min(high))), ("high", jx::n(high.max(low))), ("basis", jx::s("synthetic")), ("limited_by", jx::s(word))])),
        ("heavy_at_once", jx::n(d.heavy_slots.value)),
        ("saves_per_second", jx::obj(vec![("low", jx::n(((saves * 0.5).round() as u64).max(1))), ("high", jx::n((saves.round() as u64).max(1)))])),
        ("days_until_disk_full", Json::Null),
    ])
}

fn opt_num(v: Option<u64>) -> Json {
    v.map_or(Json::Null, jx::n)
}

fn opt_f(v: Option<f64>) -> Json {
    v.map_or(Json::Null, |x| Json::Num(format!("{}", (x * 100.0).round() / 100.0)))
}

/// A time in seconds as a decimal number, to the nanosecond: a commit of 0.92 ms is 0.00092, never rounded to 0.
fn opt_seconds(v: Option<f64>) -> Json {
    v.map_or(Json::Null, |x| Json::Num(format!("{}", ((x * 1e9).round() / 1e9).max(1e-9))))
}

/// `GET /api/v1/system/capacity`: `{source, machine, derived, estimate}`.
pub fn document(source: &str, m: &Machine, d: &Derived, p: &Profile) -> Json {
    let cgroup = match &m.cgroup {
        None => Json::Null,
        Some((cpu, mem)) => jx::obj(vec![("cpu_quota", opt_f(*cpu)), ("memory_bytes", opt_num(*mem))]),
    };
    let locked = match m.locked_memory_limit {
        Some(Some(n)) => jx::n(n),
        _ => Json::Null,
    };
    let machine = jx::obj(vec![
        ("cpus", jx::n(m.cpus)),
        ("memory_bytes", jx::n(m.memory_bytes)),
        ("memory_free_bytes", jx::n(m.memory_free_bytes)),
        ("open_files_limit", opt_num(m.open_files_limit)),
        ("locked_memory_limit_bytes", locked),
        ("overcommit_memory", opt_num(m.overcommit)),
        ("cgroup", cgroup),
        ("pressure", jx::obj(vec![("memory", opt_f(m.pressure[0])), ("cpu", opt_f(m.pressure[1])), ("io", opt_f(m.pressure[2]))])),
        (
            "disk",
            jx::obj(vec![
                ("kind", jx::s(m.disk_kind)),
                ("fs_type", jx::s(&m.fs_type)),
                ("size_bytes", opt_num(m.disk_size_bytes)),
                ("free_bytes", opt_num(m.disk_free_bytes)),
                ("commit_median_seconds", opt_seconds(p.commit_median_seconds)),
                ("commit_p99_seconds", opt_seconds(p.commit_p99_seconds)),
            ]),
        ),
        ("measured_at", p.measured_at.as_deref().map_or(Json::Null, jx::s)),
        ("conditions", p.conditions.clone().unwrap_or(Json::Null)),
    ]);
    jx::obj(vec![
        ("source", jx::s(source)),
        ("machine", machine),
        (
            "derived",
            jx::obj(vec![
                ("http_workers", d.http_workers.to_json()),
                ("http_wait_queue", d.http_wait_queue.to_json()),
                ("heavy_slots", d.heavy_slots.to_json()),
                ("http_body_allowance", d.http_body_allowance.to_json()),
                ("query_held_cells", d.query_held_cells.to_json()),
            ]),
        ),
        ("residents", residents_json(d, p.run_cost())),
        ("estimate", estimate(m, d, p)),
    ])
}

fn gib(b: u64) -> String {
    format!("{:.1} GiB", b as f64 / (1u64 << 30) as f64)
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The text form of `tfmd capacity` (names row 40); `explain` adds each derived value's formula and inputs.
pub fn text(source: &str, m: &Machine, d: &Derived, p: &Profile, explain: bool) -> String {
    let mut s = String::new();
    let scope = if source == "shell" { " (as this shell sees it)" } else { "" };
    s.push_str(&format!("This server{}: {} CPUs, {} memory ({} free), {} free on the data disk.\n", scope, m.cpus, gib(m.memory_bytes), gib(m.memory_free_bytes), m.disk_free_bytes.map_or("unknown".to_string(), gib)));
    match (&p.measured_at, p.commit_median_seconds) {
        (Some(at), Some(c)) => s.push_str(&format!("Measured on {} (synthetic): a durable commit takes {:.2} ms.\n", at, c * 1000.0)),
        _ => s.push_str("Not measured yet: `tfmd capacity measure` measures this machine.\n"),
    }
    if let Some((cpu, mem)) = &m.cgroup {
        s.push_str(&format!("Limits that apply: {} CPUs, {} memory.\n", cpu.map_or("no CPU limit".to_string(), |c| format!("{}", c)), mem.map_or("no limit on".to_string(), gib)));
    }
    s.push('\n');
    let est = estimate(m, d, p);
    match jx::Get::get(&est, "people_at_once") {
        Some(Json::Obj(_)) => {
            let o = jx::Get::get(&est, "people_at_once").cloned().unwrap_or(Json::Null);
            let (low, high) = (jx::Get::num(&o, "low").unwrap_or(0), jx::Get::num(&o, "high").unwrap_or(0));
            s.push_str(&format!("  People at once:    {} to {}, limited by {} (the bound is about {})\n", thousands(low), thousands(high), jx::Get::str(&o, "limited_by").unwrap_or(""), thousands(high)));
        }
        _ => s.push_str("  People at once:    not known until `tfmd capacity measure` has run; what limits them (limited by cpu, the one writer or the heavy slots) is told then\n"),
    }
    s.push_str(&format!("  Heavy work at once: {}, then they wait\n", d.heavy_slots.value));
    for (name, e) in [
        ("heavy_slots", &d.heavy_slots),
        ("http_workers", &d.http_workers),
        ("http_wait_queue", &d.http_wait_queue),
        ("http_body_allowance", &d.http_body_allowance),
        ("query_held_cells", &d.query_held_cells),
    ] {
        if explain {
            s.push_str(&format!("\n{} = {} ({})\n  rule: {}\n  inputs: {}\n", name, thousands(e.value), e.source(), e.formula, e.inputs.iter().map(|(k, v)| format!("{} = {}", k, thousands(*v))).collect::<Vec<_>>().join(", ")));
            if let Some(by) = e.held_by {
                s.push_str(&format!("  pinned {}, held to {}: {}\n", e.pinned.unwrap_or(0), e.value, by));
            }
            if name == "heavy_slots" {
                s.push_str(&format!("  (the divisor stands for {} CPUs and a run of 256 MiB at its limit, which costs {} on this machine)\n", m.cpus, gib(jx_input(e, "run_cost_bytes"))));
            }
        }
    }
    if explain {
        s.push_str("\nWhat lives in memory, and what bounds each (name: bound unit (where it comes from)):\n");
        for (name, bound, unit, source) in residents(d, p.run_cost()) {
            match bound {
                Some(b) => s.push_str(&format!("{}: {} {} ({})\n", name, thousands(b), unit, source)),
                None => s.push_str(&format!("{}: none ({})\n", name, source)),
            }
        }
    }
    s
}

fn jx_input(e: &Entry, name: &str) -> u64 {
    e.inputs.iter().find(|(k, _)| *k == name).map_or(0, |(_, v)| *v)
}

/// The line `tfmd settings show` prints for a derived setting (names row 8).
pub fn settings_line(name: &str, e: &Entry) -> String {
    match (e.pinned, e.held_by) {
        (None, _) => format!("  {} = auto (= {}: {})", name, thousands(e.value), e.formula),
        (Some(p), Some(by)) => format!("  {} = {} (held to {}: {})", name, thousands(p), thousands(e.value), by),
        (Some(p), None) => format!("  {} = {}", name, p),
    }
}

// ---- health -------------------------------------------------------------------------------------------------

/// One health item (names row 83).
pub fn item(code: &str, setting: Option<&str>, severity: &str, detail: &str, remedy: &str) -> Json {
    jx::obj(vec![("code", jx::s(code)), ("setting", setting.map_or(Json::Null, jx::s)), ("severity", jx::s(severity)), ("detail", jx::s(detail)), ("remedy", jx::s(remedy))])
}

/// The items of names rows 84-90 that this machine and these pins raise.
pub fn health(m: &Machine, d: &Derived, started: &Machine) -> Vec<Json> {
    let mut v = Vec::new();
    for (name, e) in [("heavy_slots", &d.heavy_slots), ("http_workers", &d.http_workers), ("http_wait_queue", &d.http_wait_queue)] {
        if let (Some(p), Some(by)) = (e.pinned, e.held_by) {
            v.push(item("pin_held", Some(name), "warning", &format!("pinned {}, held to {}: {}", p, e.value, by), &format!("Set {} to {} or less, or to auto, or give the machine more {}.", name, e.value, by)));
        }
    }
    if m.memory_bytes < (1 << 30) - (64 << 20) {
        let by = (1u64 << 30) - m.memory_bytes;
        v.push(item("below_minimum", None, "warning", &format!("usable memory is {} under about 1 GiB; heavy work runs one at a time", gib(by)), "Give the machine 1 GiB of memory or more."));
    }
    if m.unreadable {
        v.push(item("limits_unreadable", None, "warning", "the memory and CPU limits of this process could not be read (cgroup v1, or the files are missing); the figures are the whole machine's", "Run tfmd under systemd on a cgroup v2 system."));
    }
    if m.overcommit == Some(2) {
        v.push(item("overcommit_strict", None, "warning", "vm.overcommit_memory is 2 (strict): an allocation can fail and stop the server", "Set vm.overcommit_memory to 0."));
    }
    if let Some(Some(l)) = m.locked_memory_limit {
        if l < (64 << 20) {
            v.push(item("locked_memory_small", None, "warning", &format!("the locked-memory limit is {} bytes, below what the engine's memory security needs", l), "Raise LimitMEMLOCK of the service (the installed unit does)."));
        }
    }
    if network_fs(&m.fs_type) {
        v.push(item("network_filesystem", None, "error", &format!("the data directory is on {}: the journal is not safe there", m.fs_type), "Move the data directory to a local disk."));
    }
    if m.cpus != started.cpus || m.memory_bytes != started.memory_bytes {
        v.push(item("restart_needed", None, "info", "the CPUs or memory changed since the server started: takes effect at restart", "Restart tfmd to use them."));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(cpus: u64, mem: u64, total_binds: bool) -> Machine {
        Machine {
            cpus,
            memory_bytes: mem,
            total_binds,
            memory_free_bytes: mem,
            open_files_limit: Some(1 << 20),
            locked_memory_limit: Some(None),
            overcommit: Some(0),
            cgroup: None,
            pressure: [None; 3],
            disk_kind: "unknown",
            fs_type: "ext4".into(),
            disk_size_bytes: Some(100 << 30),
            disk_free_bytes: Some(50 << 30),
            unreadable: false,
            baseline_bytes: 100 << 20,
        }
    }

    #[test]
    fn the_kernels_files_are_read() {
        assert_eq!(parse_limit("max\n"), None);
        assert_eq!(parse_limit("1073741824\n"), Some(1 << 30));
        assert_eq!(parse_cpu_max("200000 100000\n"), Some(2.0));
        assert_eq!(parse_cpu_max("150000 100000"), Some(1.5));
        assert_eq!(parse_cpu_max("max 100000"), None);
        assert_eq!(parse_pressure("some avg10=1.25 avg60=0.00 avg300=0.00 total=1\nfull avg10=0.5 avg60=0 avg300=0 total=0\n"), Some(1.25));
        assert_eq!(parse_key("MemTotal:       16000 kB\nMemAvailable:   8000 kB\n", "MemAvailable", 1024), Some(8000 * 1024));
        assert_eq!(parse_key("anon 5\nactive_file 7\n", "active_file", 1), Some(7));
        assert_eq!(parse_self_cgroup("0::/user.slice/x.scope\n"), Some("/user.slice/x.scope".into()));
        assert_eq!(parse_self_cgroup("12:memory:/a\n"), None);
        let l = "Max open files            1024                 524288               files\nMax locked memory         unlimited            unlimited            bytes\n";
        assert_eq!(parse_limits_row(l, "Max open files"), Some(Some(1024)));
        assert_eq!(parse_limits_row(l, "Max locked memory"), Some(None));
    }

    #[test]
    fn the_small_machine_gets_one_heavy_slot_and_the_big_one_gets_its_cpus() {
        // 1 GiB and 2 CPUs inside a cgroup: the share is under one run, so one at a time
        let small = machine(2, 1 << 30, false);
        let d = derive(&small, DEFAULT_RUN_COST_BYTES, &Pins::default());
        assert_eq!(d.heavy_slots.value, 1);
        assert_eq!(d.http_workers.value, 16);
        assert_eq!(d.http_wait_queue.value, 64);
        // a big one: the CPUs bind
        let big = machine(6, 11 << 30, true);
        assert_eq!(derive(&big, DEFAULT_RUN_COST_BYTES, &Pins::default()).heavy_slots.value, 6);
        // the floor of two slots when memory allows two
        let mid = machine(1, 4 << 30, false);
        assert_eq!(derive(&mid, DEFAULT_RUN_COST_BYTES, &Pins::default()).heavy_slots.value, 2);
        assert_eq!(auto_slots(1, 0), 1);
        assert_eq!(auto_slots(8, 3), 3);
    }

    #[test]
    fn a_pin_above_what_memory_allows_is_held_and_one_within_it_is_honoured() {
        let m = machine(2, 2 << 30, false);
        let held = derive(&m, DEFAULT_RUN_COST_BYTES, &Pins { heavy_slots: Some(24), ..Default::default() });
        assert_eq!((held.heavy_slots.value, held.heavy_slots.pinned, held.heavy_slots.held_by), (2, Some(24), Some("memory")));
        let j = held.heavy_slots.to_json().to_text();
        assert!(j.contains("\"held_to\":2") && j.contains("\"held_by\":\"memory\"") && j.contains("\"pinned\":24"), "{}", j);
        let ok = derive(&m, DEFAULT_RUN_COST_BYTES, &Pins { heavy_slots: Some(1), ..Default::default() });
        assert_eq!((ok.heavy_slots.value, ok.heavy_slots.held_by), (1, None));
        assert!(!ok.heavy_slots.to_json().to_text().contains("held_to"));
        assert_eq!(settings_line("heavy_slots", &held.heavy_slots), "  heavy_slots = 24 (held to 2: memory)");
        assert_eq!(settings_line("heavy_slots", &ok.heavy_slots), "  heavy_slots = 1");
        assert!(settings_line("heavy_slots", &derive(&m, DEFAULT_RUN_COST_BYTES, &Pins::default()).heavy_slots).starts_with("  heavy_slots = auto (= 2: "));
    }

    #[test]
    fn a_held_pin_is_what_the_shown_inputs_give_for_any_run_cost() {
        // fix round 1 item 4: the value of a held pin is floor(heavy_share_bytes / run_cost_bytes) of the inputs the document shows
        for (mem, binds) in [(11u64 << 30, true), (11 << 30, false), (3 << 30, false)] {
            let m = machine(6, mem, binds);
            for cost in [DEFAULT_RUN_COST_BYTES, 295 << 20, 310_087_680, 700 << 20] {
                let d = derive(&m, cost, &Pins { heavy_slots: Some(256), ..Default::default() });
                let e = &d.heavy_slots;
                let inp = |k: &str| e.inputs.iter().find(|(n, _)| *n == k).map(|(_, v)| *v).unwrap();
                let fits = (inp("heavy_share_bytes") / inp("run_cost_bytes")).max(1);
                assert_eq!((e.value, e.pinned, e.held_by), (fits, Some(256), Some("memory")), "{} {} {}", mem, binds, cost);
                let j = jx::Get::get(&document("server", &m, &d, &Profile::default()), "derived").cloned().unwrap();
                let hs = jx::Get::get(&j, "heavy_slots").cloned().unwrap();
                assert_eq!(jx::Get::num(&hs, "held_to"), Some(fits));
                assert_eq!(jx::Get::num(&hs, "value"), Some(fits));
                // a pin that fits is the value itself
                let ok = derive(&m, cost, &Pins { heavy_slots: Some(fits), ..Default::default() });
                assert_eq!((ok.heavy_slots.value, ok.heavy_slots.held_by), (fits, None));
            }
        }
    }

    #[test]
    fn a_commit_of_under_a_millisecond_is_shown_in_seconds_and_is_never_rounded_to_zero() {
        // fix round 1 item 1
        let m = machine(2, 1 << 30, false);
        let d = derive(&m, DEFAULT_RUN_COST_BYTES, &Pins::default());
        let p = Profile { measured_at: Some("2026-12-01T10:00:00Z".into()), commit_median_seconds: Some(0.00092), commit_p99_seconds: Some(0.0041), run_cost_bytes: Some(300 << 20), conditions: None };
        let doc = document("server", &m, &d, &p);
        let disk = jx::Get::get(&jx::Get::get(&doc, "machine").cloned().unwrap(), "disk").cloned().unwrap();
        let num = |k: &str| match jx::Get::get(&disk, k) {
            Some(Json::Num(n)) => n.parse::<f64>().unwrap(),
            o => panic!("{:?}", o),
        };
        assert_eq!((num("commit_median_seconds"), num("commit_p99_seconds")), (0.00092, 0.0041));
        // the file keeps it to the nanosecond too
        let dir = std::env::temp_dir().join(format!("capacity-seconds-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        p.save(&dir).unwrap();
        let back = Profile::load(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!((back.commit_median_seconds.unwrap() - 0.00092).abs() < 1e-9 && back.commit_p99_seconds.unwrap() >= back.commit_median_seconds.unwrap());
        // the estimate follows: about 1 / median saves a second, and never more than 2 / median
        let est = jx::Get::get(&doc, "estimate").cloned().unwrap();
        let saves = jx::Get::get(&est, "saves_per_second").cloned().unwrap();
        let high = jx::Get::num(&saves, "high").unwrap() as f64;
        assert!(high >= 0.9 / 0.00092 && high <= 1.1 / 0.00092, "{}", high);
        // the text names what limits the people and the heavy work
        let t = text("server", &m, &d, &p, false);
        assert!(t.contains("People at once") && t.contains("limited by") && t.contains("Heavy work at once"), "{}", t);
    }

    #[test]
    fn the_people_estimate_never_passes_the_bound_that_binds() {
        // fix round 2 item 1: event streams (256) bind; one figure to the nearest would be 300
        let m = machine(6, 11 << 30, true);
        let d = derive(&m, DEFAULT_RUN_COST_BYTES, &Pins::default());
        let p = Profile { measured_at: Some("2026-12-01T10:00:00Z".into()), commit_median_seconds: Some(0.0001), commit_p99_seconds: Some(0.0004), run_cost_bytes: None, conditions: None };
        let est = estimate(&m, &d, &p);
        let people = jx::Get::get(&est, "people_at_once").cloned().unwrap();
        assert_eq!(jx::Get::str(&people, "limited_by"), Some("event_streams"));
        let (low, high) = (jx::Get::num(&people, "low").unwrap(), jx::Get::num(&people, "high").unwrap());
        assert!(high <= 256 && low <= high, "{} {}", low, high);
        assert_eq!(high, 200);
        // the rounding itself: down only where nearest would pass the cap
        assert_eq!(one_figure(256.0, 256.0), 200);
        assert_eq!(one_figure(240.0, 240.0), 200);
        assert_eq!(one_figure(260.0, 1000.0), 300);
        assert_eq!(one_figure(1440.0, 1440.0), 1000);
        assert_eq!(one_figure(3600.0, 3600.0), 3000);
        assert_eq!(one_figure(3400.0, 3400.0), 3000);
        assert_eq!(one_figure(0.4, 0.4), 1);
    }

    #[test]
    fn the_document_has_its_four_members_and_the_estimate_waits_for_a_measurement() {
        let m = machine(2, 1 << 30, false);
        let d = derive(&m, DEFAULT_RUN_COST_BYTES, &Pins::default());
        let doc = document("server", &m, &d, &Profile::default());
        for k in ["source", "machine", "derived", "estimate"] {
            assert!(jx::Get::get(&doc, k).is_some(), "{}", k);
        }
        assert!(doc.to_text().contains("\"people_at_once\":null"));
        let p = Profile { measured_at: Some("2026-12-01T10:00:00Z".into()), commit_median_seconds: Some(0.0004), commit_p99_seconds: Some(0.002), run_cost_bytes: Some(300 << 20), conditions: None };
        let doc = document("shell", &m, &d, &p);
        let est = jx::Get::get(&doc, "estimate").cloned().unwrap();
        let ppl = jx::Get::get(&est, "people_at_once").cloned().unwrap();
        assert!(jx::Get::num(&ppl, "low").unwrap() <= jx::Get::num(&ppl, "high").unwrap());
        assert_eq!(jx::Get::str(&ppl, "basis"), Some("synthetic"));
    }

    #[test]
    fn health_names_a_held_pin_and_a_small_machine() {
        let m = machine(2, 512 << 20, false);
        let d = derive(&m, DEFAULT_RUN_COST_BYTES, &Pins { heavy_slots: Some(5), ..Default::default() });
        let h: Vec<String> = health(&m, &d, &m).iter().map(|j| j.to_text()).collect();
        assert!(h.iter().any(|t| t.contains("\"code\":\"pin_held\"") && t.contains("pinned 5, held to 1: memory")), "{:?}", h);
        assert!(h.iter().any(|t| t.contains("below_minimum")), "{:?}", h);
    }

    #[test]
    fn the_residents_share_and_its_two_derived_settings_follow_rows_111_to_117() {
        // row 111 and clarification (a): a quarter of (memory - baseline [- 512 MiB when MemTotal binds]), so half of heavy_share
        let gib = 1u64 << 30;
        for (mem, binds) in [(16 * gib, true), (16 * gib, false), (4 * gib, true)] {
            let m = machine(4, mem, binds);
            let want = (mem - m.baseline_bytes - if binds { 512 << 20 } else { 0 }) / 4;
            assert_eq!(residents_share(&m), want, "{} {}", mem, binds);
            assert_eq!(residents_share(&m), heavy_share(&m) / 2);
            let d = derive(&m, DEFAULT_RUN_COST_BYTES, &Pins::default());
            // row 112: half the share for bodies, at least 64 MiB; row 113: the other half over 64 bytes a cell, from 1,000,000 to 20,000,000
            assert_eq!(d.http_body_allowance.value, (want / 2).max(64 << 20));
            assert_eq!(d.query_held_cells.value, ((want - want / 2) / 64).clamp(1_000_000, 20_000_000));
            assert_eq!((d.http_body_allowance.source(), d.query_held_cells.source()), ("auto", "auto"));
            let inp = |e: &Entry, k: &str| e.inputs.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
            assert_eq!(inp(&d.http_body_allowance, "residents_share_bytes"), Some(want));
            assert_eq!(inp(&d.query_held_cells, "cell_bytes"), Some(64));
            assert_eq!(inp(&d.query_held_cells, "memory_bytes"), Some(mem));
        }
        // a small machine takes the floors; a pin is the value, whatever the machine (it is never held to memory)
        let small = machine(1, 1 << 30, true);
        let d = derive(&small, DEFAULT_RUN_COST_BYTES, &Pins::default());
        assert_eq!((d.http_body_allowance.value, d.query_held_cells.value), (64 << 20, 1_000_000));
        let pinned = derive(&small, DEFAULT_RUN_COST_BYTES, &Pins { http_body_allowance: Some(4 << 20), query_held_cells: Some(5000), ..Default::default() });
        assert_eq!((pinned.http_body_allowance.value, pinned.query_held_cells.value), (4 << 20, 5000));
        assert_eq!((pinned.http_body_allowance.source(), pinned.http_body_allowance.held_by), ("pinned", None));
        // row 115 and clarification (f): a pinned byte value is plain digits
        assert_eq!(settings_line("http_body_allowance", &pinned.http_body_allowance), "  http_body_allowance = 4194304");
        assert!(settings_line("query_held_cells", &d.query_held_cells).starts_with("  query_held_cells = auto (= 1,000,000: "));
    }

    #[test]
    fn the_document_names_every_resident_with_its_bound_and_the_text_says_so() {
        // rows 114, 116, 117 and clarification (c)
        let m = machine(4, 8 << 30, true);
        let d = derive(&m, DEFAULT_RUN_COST_BYTES, &Pins::default());
        let doc = document("server", &m, &d, &Profile::default());
        let der = jx::Get::get(&doc, "derived").cloned().unwrap();
        for k in ["http_workers", "http_wait_queue", "heavy_slots", "http_body_allowance", "query_held_cells"] {
            assert!(jx::Get::get(&der, k).is_some(), "{}", k);
        }
        let Some(Json::Arr(res)) = jx::Get::get(&doc, "residents").cloned() else { panic!("residents is a list") };
        let names: Vec<&str> = res.iter().map(|r| jx::Get::str(r, "name").unwrap()).collect();
        assert_eq!(names, ["request_bodies", "held_cells", "event_streams", "sessions", "heavy_runs"]);
        let unit_source: Vec<(&str, &str)> = res.iter().map(|r| (jx::Get::str(r, "unit").unwrap(), jx::Get::str(r, "source").unwrap())).collect();
        assert_eq!(
            unit_source,
            [
                ("bytes", "http_body_allowance"),
                ("cells", "query_held_cells"),
                ("streams", "http.streams"),
                ("sessions", "no server-wide bound; 200 a person"),
                ("bytes", "heavy_slots x run_cost_bytes")
            ]
        );
        assert_eq!(jx::Get::num(&res[0], "bound"), Some(d.http_body_allowance.value));
        assert_eq!(jx::Get::num(&res[1], "bound"), Some(d.query_held_cells.value));
        assert_eq!(jx::Get::num(&res[2], "bound"), Some(256));
        assert_eq!(jx::Get::get(&res[3], "bound"), Some(&Json::Null));
        assert_eq!(jx::Get::num(&res[4], "bound"), Some(d.heavy_slots.value * DEFAULT_RUN_COST_BYTES));
        // the text: one line for each resident, only with --explain
        let t = text("server", &m, &d, &Profile::default(), true);
        assert!(t.contains("\nsessions: none (no server-wide bound; 200 a person)\n"), "{}", t);
        assert!(t.contains("\nevent_streams: 256 streams (http.streams)\n") && t.contains("\nheld_cells: "), "{}", t);
        assert!(t.contains("http_body_allowance = ") && t.contains("query_held_cells = "), "{}", t);
        assert!(!text("server", &m, &d, &Profile::default(), false).contains("request_bodies"));
    }

    #[test]
    fn a_reading_of_this_machine_is_sane() {
        let m = read_machine(Path::new("/"));
        assert!(m.cpus >= 1 && m.memory_bytes > (64 << 20) && m.baseline_bytes >= BASELINE_MIN);
    }
}
