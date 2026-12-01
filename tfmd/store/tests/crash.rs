// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Test group 3, crash safety. The parent starts a child process (this same test binary, running
//! `crash_child`) that writes numbered batches to a SQLCipher database in a loop and prints each
//! batch number to a pipe after the store acknowledges it. The parent kills the child with SIGKILL
//! at a random moment, then opens the database and checks that the integrity checks pass and that
//! it holds exactly the first N batches, none partial, with N at least the last acknowledged
//! number (and at most one more: a batch committed whose acknowledgement was cut off).

mod common;
use common::*;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use store::{Batch, Direction, Reader, SqlStore, Store};

const ROWS_PER_BATCH: usize = 25;
const DATA_KS: u32 = 16;
const COUNT_KS: u32 = 17;
const KILLS: usize = 100;

fn row_key(n: u64, j: usize) -> Vec<u8> {
    format!("b{:08}:{:03}", n, j).into_bytes()
}

fn row_val(n: u64, j: usize) -> Vec<u8> {
    let mut v = format!("batch {} row {} ", n, j).into_bytes();
    v.extend(std::iter::repeat_n((n as u8) ^ (j as u8), 600));
    v
}

/// Runs only when the parent starts it (the variable names the database path).
#[test]
fn crash_child() {
    let Ok(path) = std::env::var("TFMD_CRASH_CHILD_DB") else { return };
    let path = Path::new(&path);
    let s = SqlStore::open(path, Some(&test_key(7))).unwrap();
    let mut n = match s.get(COUNT_KS, b"count").unwrap() {
        Some(v) => u64::from_be_bytes(v.try_into().unwrap()),
        None => 0,
    };
    let out = std::io::stdout();
    loop {
        n += 1;
        let mut b = Batch::new();
        for j in 0..ROWS_PER_BATCH {
            b.put(DATA_KS, &row_key(n, j), &row_val(n, j));
        }
        b.put(COUNT_KS, b"count", &n.to_be_bytes());
        s.batch(b).unwrap();
        let mut o = out.lock();
        writeln!(o, "{}", n).unwrap();
        o.flush().unwrap();
    }
}

fn check(s: &SqlStore, acked: u64) -> u64 {
    let problems = s.integrity_problems().unwrap();
    assert!(problems.is_empty(), "integrity problems: {:?}", problems);
    let n = match s.get(COUNT_KS, b"count").unwrap() {
        Some(v) => u64::from_be_bytes(v.try_into().unwrap()),
        None => 0,
    };
    assert!(n >= acked, "acknowledged batch {} lost (database holds {})", acked, n);
    assert!(n <= acked + 1, "database holds {} but only {} were acknowledged", n, acked);
    // exactly the rows of batches 1..=n, all whole
    let rows = s.range(DATA_KS, None, None, Direction::Forward, None).unwrap();
    assert_eq!(rows.len() as u64, n * ROWS_PER_BATCH as u64, "partial or extra batch");
    for (i, (k, v)) in rows.iter().enumerate() {
        let b = i as u64 / ROWS_PER_BATCH as u64 + 1;
        let j = i % ROWS_PER_BATCH;
        assert_eq!(*k, row_key(b, j));
        assert_eq!(*v, row_val(b, j));
    }
    n
}

#[test]
fn crash_kill_sigkill_many_times() {
    let d = TempDir::new("crash");
    let db = d.db();
    drop(SqlStore::create(&db, &test_key(7)).unwrap());
    let exe = std::env::current_exe().unwrap();
    let mut acked = 0u64;
    let mut committed_unacked = 0;
    let mut seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64 | 1;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for kill in 0..KILLS {
        let mut child = Command::new(&exe)
            .args(["crash_child", "--exact", "--nocapture", "--test-threads=1"])
            .env("TFMD_CRASH_CHILD_DB", &db)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap());
        // Wait for the child to be committing, then let it run a random while.
        #[allow(unused_assignments)]
        let mut last = None;
        let mut line = String::new();
        let want_batches = rnd() % 30; // kill after 0..29 further acknowledgements ...
        let mut got = 0;
        loop {
            line.clear();
            if lines.read_line(&mut line).unwrap() == 0 {
                panic!("child ended on its own (kill {})", kill);
            }
            // the harness prints its own lines; only a bare number is an acknowledgement
            if let Ok(n) = line.trim().parse::<u64>() {
                last = Some(n);
                got += 1;
                if got > want_batches {
                    break;
                }
            }
        }
        // ... plus a random delay of up to 3 ms, so the kill lands inside a commit at times.
        std::thread::sleep(std::time::Duration::from_micros(rnd() % 3000));
        child.kill().unwrap(); // SIGKILL
        child.wait().unwrap();
        // Acknowledgements written before the kill are still in the pipe.
        let mut last = last.expect("at least one acknowledgement was read");
        for l in lines.lines() {
            if let Ok(n) = l.unwrap().trim().parse::<u64>() {
                last = n;
            }
        }
        assert!(last >= acked, "child numbering went back");
        acked = last;
        let s = SqlStore::open(&db, Some(&test_key(7))).unwrap_or_else(|e| panic!("open after kill {}: {}", kill, e));
        let n = check(&s, acked);
        if n > acked {
            committed_unacked += 1;
        }
        acked = n; // a committed-but-unacknowledged batch counts from now on
        drop(s);
    }
    println!(
        "crash test: {} SIGKILLs, {} batches in the database ({} kills landed after a commit but before its acknowledgement), no failure",
        KILLS, acked, committed_unacked
    );
    assert!(acked >= KILLS as u64);
}
