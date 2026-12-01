// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Test group 4: compatibility, mandatory refusal, FIFO, timeouts, deadlocks, release on end.

use locks::{LockError, LockManager, Mode, Target};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NOW: Duration = Duration::ZERO;
const LONG: Duration = Duration::from_secs(10);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn rec(id: &str) -> Target {
    Target::Record(1, id.as_bytes().to_vec())
}

/// Waits until the manager lists `n` waiting requests (so a test knows its threads are queued).
fn wait_for_waiters(m: &LockManager, n: usize) {
    let t = Instant::now();
    while m.list().iter().filter(|l| l.waiting).count() < n {
        assert!(t.elapsed() < Duration::from_secs(5), "waiters never queued");
        std::thread::sleep(ms(2));
    }
}

#[test]
fn compatibility_rules() {
    let m = LockManager::new();
    m.lock_record(1, 1, b"r", Mode::Shared, NOW).unwrap();
    m.lock_record(2, 1, b"r", Mode::Shared, NOW).unwrap(); // several shared
    assert!(matches!(m.lock_record(3, 1, b"r", Mode::Update, NOW), Err(LockError::Locked { .. })));
    m.release(1, &rec("r"));
    m.release(2, &rec("r"));
    m.lock_record(1, 1, b"r", Mode::Update, NOW).unwrap(); // or one update
    assert_eq!(m.lock_record(2, 1, b"r", Mode::Shared, NOW), Err(LockError::Locked { holder: 1 }));
    assert_eq!(m.lock_record(2, 1, b"r", Mode::Update, NOW), Err(LockError::Locked { holder: 1 }));
    m.lock_record(1, 1, b"r", Mode::Shared, NOW).unwrap(); // own weaker request keeps the update lock
    assert_eq!(m.held_mode(1, &rec("r")), Some(Mode::Update));
    m.lock_record(2, 1, b"other", Mode::Update, NOW).unwrap(); // other records are independent
    m.lock_record(2, 2, b"r", Mode::Update, NOW).unwrap(); // same id in another file too
    // upgrade of a sole shared holder
    m.lock_record(5, 1, b"u", Mode::Shared, NOW).unwrap();
    m.lock_record(5, 1, b"u", Mode::Update, NOW).unwrap();
    assert_eq!(m.held_mode(5, &rec("u")), Some(Mode::Update));
    // upgrade refused while another shares
    m.lock_record(6, 1, b"v", Mode::Shared, NOW).unwrap();
    m.lock_record(7, 1, b"v", Mode::Shared, NOW).unwrap();
    assert_eq!(m.lock_record(6, 1, b"v", Mode::Update, NOW), Err(LockError::Locked { holder: 7 }));
}

#[test]
fn file_lock_excludes_other_sessions_record_locks() {
    let m = LockManager::new();
    m.lock_record(1, 1, b"a", Mode::Shared, NOW).unwrap();
    // file lock refused while another session holds a record lock in the file
    assert_eq!(m.lock_file(2, 1, NOW), Err(LockError::Locked { holder: 1 }));
    // but fine in another file, and for a session whose own record locks are the only ones
    m.lock_file(2, 2, NOW).unwrap();
    m.release(1, &rec("a"));
    m.lock_record(2, 1, b"mine", Mode::Update, NOW).unwrap();
    m.lock_file(2, 1, NOW).unwrap();
    // while it is held, others get neither record nor file locks in that file
    assert_eq!(m.lock_record(1, 1, b"a", Mode::Shared, NOW), Err(LockError::Locked { holder: 2 }));
    assert_eq!(m.lock_file(1, 1, NOW), Err(LockError::Locked { holder: 2 }));
    m.lock_record(1, 3, b"a", Mode::Shared, NOW).unwrap();
    m.release(2, &Target::File(1));
    m.lock_record(1, 1, b"a", Mode::Shared, NOW).unwrap();
}

#[test]
fn mandatory_refusal_and_implicit_lock() {
    let m = LockManager::new();
    // nobody holds anything: the write takes and releases the lock implicitly
    let t = m.begin_write(1, 1, b"r").unwrap();
    assert_eq!(m.held_mode(1, &rec("r")), Some(Mode::Update));
    assert!(matches!(m.lock_record(2, 1, b"r", Mode::Shared, NOW), Err(LockError::Locked { .. })));
    m.finish_write(t);
    assert!(m.list().is_empty());
    // another session holds a shared lock: refused, and nothing changes
    m.lock_record(2, 1, b"r", Mode::Shared, NOW).unwrap();
    assert_eq!(m.begin_write(1, 1, b"r").unwrap_err(), LockError::Locked { holder: 2 });
    assert_eq!(m.list().len(), 1);
    m.release(2, &rec("r"));
    // another session holds the update lock: refused; the holder itself may write
    m.lock_record(2, 1, b"r", Mode::Update, NOW).unwrap();
    assert_eq!(m.begin_write(1, 1, b"r").unwrap_err(), LockError::Locked { holder: 2 });
    let t = m.begin_write(2, 1, b"r").unwrap();
    m.finish_write(t);
    assert_eq!(m.held_mode(2, &rec("r")), Some(Mode::Update), "an explicit lock survives the write");
    m.release(2, &rec("r"));
    // a shared holder writes by upgrading, and goes back to shared afterwards
    m.lock_record(3, 1, b"s", Mode::Shared, NOW).unwrap();
    let t = m.begin_write(3, 1, b"s").unwrap();
    assert_eq!(m.held_mode(3, &rec("s")), Some(Mode::Update));
    m.finish_write(t);
    assert_eq!(m.held_mode(3, &rec("s")), Some(Mode::Shared));
    // a file lock holder may write any record of the file; others are refused
    m.lock_file(4, 9, NOW).unwrap();
    let t = m.begin_write(4, 9, b"anything").unwrap();
    m.finish_write(t);
    assert_eq!(m.begin_write(1, 9, b"anything").unwrap_err(), LockError::Locked { holder: 4 });
}

#[test]
fn waiters_are_served_first_in_first_out() {
    let m = Arc::new(LockManager::new());
    m.lock_record(1, 1, b"r", Mode::Update, NOW).unwrap();
    let order = Arc::new(Mutex::new(Vec::new()));
    let mut hs = Vec::new();
    for s in 2..=5u64 {
        let (mm, order) = (m.clone(), order.clone());
        hs.push(std::thread::spawn(move || {
            mm.lock_record(s, 1, b"r", Mode::Update, LONG).unwrap();
            order.lock().unwrap().push(s);
            std::thread::sleep(ms(10));
            mm.release(s, &rec("r"));
        }));
        wait_for_waiters(&m, (s - 1) as usize); // queue them strictly one after another
    }
    m.release(1, &rec("r"));
    for h in hs {
        h.join().unwrap();
    }
    assert_eq!(*order.lock().unwrap(), vec![2, 3, 4, 5]);
    assert!(m.list().is_empty());
}

#[test]
fn a_shared_request_does_not_jump_a_waiting_update() {
    let m = Arc::new(LockManager::new());
    m.lock_record(1, 1, b"r", Mode::Shared, NOW).unwrap();
    let m2 = m.clone();
    let h = std::thread::spawn(move || m2.lock_record(2, 1, b"r", Mode::Update, LONG));
    wait_for_waiters(&m, 1);
    // compatible with the holder, but an update waits ahead: it queues (here, times out)
    assert_eq!(m.lock_record(3, 1, b"r", Mode::Shared, ms(50)), Err(LockError::Timeout));
    m.release(1, &rec("r"));
    h.join().unwrap().unwrap();
}

#[test]
fn timeout_returns_and_leaves_no_trace() {
    let m = LockManager::new();
    m.lock_record(1, 1, b"r", Mode::Update, NOW).unwrap();
    let t = Instant::now();
    assert_eq!(m.lock_record(2, 1, b"r", Mode::Update, ms(120)), Err(LockError::Timeout));
    let e = t.elapsed();
    assert!(e >= ms(120) && e < Duration::from_secs(3), "waited {:?}", e);
    assert!(m.list().iter().all(|l| !l.waiting), "timed-out request still queued");
    // the lock is grantable once released, with no stale waiter ahead
    m.release(1, &rec("r"));
    m.lock_record(3, 1, b"r", Mode::Update, NOW).unwrap();
}

#[test]
fn two_session_deadlock_refused_at_once() {
    let m = Arc::new(LockManager::new());
    m.lock_record(1, 1, b"a", Mode::Update, NOW).unwrap();
    m.lock_record(2, 1, b"b", Mode::Update, NOW).unwrap();
    let m1 = m.clone();
    let h = std::thread::spawn(move || m1.lock_record(1, 1, b"b", Mode::Update, LONG));
    wait_for_waiters(&m, 1);
    let t = Instant::now();
    assert_eq!(m.lock_record(2, 1, b"a", Mode::Update, LONG), Err(LockError::Deadlock));
    assert!(t.elapsed() < Duration::from_secs(1), "deadlock was not refused at once");
    // the refused session still holds its lock; once it lets go the first proceeds
    m.release(2, &rec("b"));
    h.join().unwrap().unwrap();
}

#[test]
fn three_session_deadlock_refused_at_once() {
    let m = Arc::new(LockManager::new());
    for (s, r) in [(1u64, "a"), (2, "b"), (3, "c")] {
        m.lock_record(s, 1, r.as_bytes(), Mode::Update, NOW).unwrap();
    }
    let (m1, m2) = (m.clone(), m.clone());
    let h1 = std::thread::spawn(move || m1.lock_record(1, 1, b"b", Mode::Update, LONG));
    wait_for_waiters(&m, 1);
    let h2 = std::thread::spawn(move || m2.lock_record(2, 1, b"c", Mode::Update, LONG));
    wait_for_waiters(&m, 2);
    let t = Instant::now();
    assert_eq!(m.lock_record(3, 1, b"a", Mode::Update, LONG), Err(LockError::Deadlock));
    assert!(t.elapsed() < Duration::from_secs(1));
    // no false alarm: 3 not in a cycle once it asks for something nobody waits on
    m.release(3, &rec("c"));
    h2.join().unwrap().unwrap();
    m.end_session(2);
    h1.join().unwrap().unwrap();
}

#[test]
fn upgrade_deadlock_between_two_shared_holders() {
    let m = Arc::new(LockManager::new());
    m.lock_record(1, 1, b"r", Mode::Shared, NOW).unwrap();
    m.lock_record(2, 1, b"r", Mode::Shared, NOW).unwrap();
    let m1 = m.clone();
    let h = std::thread::spawn(move || m1.lock_record(1, 1, b"r", Mode::Update, LONG));
    wait_for_waiters(&m, 1);
    assert_eq!(m.lock_record(2, 1, b"r", Mode::Update, LONG), Err(LockError::Deadlock));
    m.release(2, &rec("r"));
    h.join().unwrap().unwrap();
}

#[test]
fn no_false_deadlock_for_a_plain_chain() {
    let m = Arc::new(LockManager::new());
    m.lock_record(1, 1, b"a", Mode::Update, NOW).unwrap();
    m.lock_record(2, 1, b"b", Mode::Update, NOW).unwrap();
    let m1 = m.clone();
    let h = std::thread::spawn(move || m1.lock_record(3, 1, b"a", Mode::Update, LONG));
    wait_for_waiters(&m, 1);
    // 2 waits for a (held by 1, with 3 queued ahead of it): a chain, not a cycle
    let m2 = m.clone();
    let h2 = std::thread::spawn(move || m2.lock_record(2, 1, b"a", Mode::Update, LONG));
    wait_for_waiters(&m, 2);
    m.end_session(1);
    h.join().unwrap().unwrap();
    m.end_session(3);
    h2.join().unwrap().unwrap();
}

#[test]
fn locks_are_released_when_the_session_ends() {
    let m = Arc::new(LockManager::new());
    m.lock_record(1, 1, b"a", Mode::Update, NOW).unwrap();
    m.lock_record(1, 1, b"b", Mode::Shared, NOW).unwrap();
    m.lock_file(1, 2, NOW).unwrap();
    let m2 = m.clone();
    let h = std::thread::spawn(move || m2.lock_record(2, 1, b"a", Mode::Update, LONG));
    wait_for_waiters(&m, 1);
    m.end_session(1);
    h.join().unwrap().unwrap();
    assert_eq!(m.held_by(1), vec![]);
    m.lock_file(3, 2, NOW).unwrap();
    m.lock_record(3, 1, b"b", Mode::Update, NOW).unwrap();
    // a session that ends while waiting is told so
    let m3 = m.clone();
    let h = std::thread::spawn(move || m3.lock_record(4, 1, b"b", Mode::Update, LONG));
    wait_for_waiters(&m, 1);
    m.end_session(4);
    assert_eq!(h.join().unwrap(), Err(LockError::SessionEnded));
    m.end_session(2);
    m.end_session(3);
    assert!(m.list().is_empty());
}

#[test]
fn a_session_cannot_wait_on_two_things() {
    let m = Arc::new(LockManager::new());
    m.lock_record(1, 1, b"a", Mode::Update, NOW).unwrap();
    let m2 = m.clone();
    let h = std::thread::spawn(move || m2.lock_record(2, 1, b"a", Mode::Update, ms(300)));
    wait_for_waiters(&m, 1);
    assert_eq!(m.lock_record(2, 1, b"z", Mode::Update, NOW), Err(LockError::Busy));
    assert_eq!(h.join().unwrap(), Err(LockError::Timeout));
}

// ---- writer preference (design 7a item 5) ------------------------------------------------

#[test]
fn a_waiting_file_lock_is_not_starved_by_new_record_locks() {
    let m = Arc::new(LockManager::new());
    m.lock_record(1, 1, b"a", Mode::Update, NOW).unwrap();
    let m2 = m.clone();
    let h = std::thread::spawn(move || m2.lock_file(2, 1, LONG));
    wait_for_waiters(&m, 1);
    // a new session asking for a record of that file now queues behind the file lock:
    // refused at once when it will not wait, and it times out when it does
    assert_eq!(m.lock_record(3, 1, b"b", Mode::Shared, NOW), Err(LockError::Locked { holder: 2 }));
    assert_eq!(m.lock_record(3, 1, b"b", Mode::Update, ms(60)), Err(LockError::Timeout));
    // a record of another file is not held back
    m.lock_record(3, 2, b"b", Mode::Update, NOW).unwrap();
    // the file lock is granted as soon as the earlier holder leaves
    m.release(1, &rec("a"));
    h.join().unwrap().unwrap();
    assert_eq!(m.lock_record(3, 1, b"b", Mode::Shared, NOW), Err(LockError::Locked { holder: 2 }));
}

#[test]
fn a_record_waiter_behind_a_file_lock_gets_the_record_when_the_file_lock_ends() {
    let m = Arc::new(LockManager::new());
    m.lock_record(1, 1, b"a", Mode::Update, NOW).unwrap();
    let m2 = m.clone();
    let hf = std::thread::spawn(move || m2.lock_file(2, 1, LONG));
    wait_for_waiters(&m, 1);
    let m3 = m.clone();
    let hr = std::thread::spawn(move || m3.lock_record(3, 1, b"b", Mode::Update, LONG));
    wait_for_waiters(&m, 2);
    m.release(1, &rec("a"));
    hf.join().unwrap().unwrap();
    // the file lock came first; the record request still waits for it
    std::thread::sleep(ms(50));
    assert_eq!(m.held_mode(3, &rec("b")), None);
    assert!(m.release(2, &Target::File(1)));
    hr.join().unwrap().unwrap();
    assert_eq!(m.held_mode(3, &rec("b")), Some(Mode::Update));
}

#[test]
fn a_session_already_holding_records_in_the_file_is_not_held_back() {
    let m = Arc::new(LockManager::new());
    m.lock_record(1, 1, b"a", Mode::Update, NOW).unwrap();
    let m2 = m.clone();
    let h = std::thread::spawn(move || m2.lock_file(2, 1, LONG));
    wait_for_waiters(&m, 1);
    // session 1 must be able to finish its work, or the file lock could never be granted
    m.lock_record(1, 1, b"b", Mode::Update, NOW).unwrap();
    m.lock_record(1, 1, b"a", Mode::Update, NOW).unwrap();
    m.end_session(1);
    h.join().unwrap().unwrap();
}

#[test]
fn writer_preference_does_not_hide_a_deadlock() {
    let m = Arc::new(LockManager::new());
    // 3 holds the file lock of file 1; 1 holds a record in file 2 and waits for a record of file 1
    m.lock_file(3, 1, NOW).unwrap();
    m.lock_record(1, 2, b"x", Mode::Update, NOW).unwrap();
    let m2 = m.clone();
    let h = std::thread::spawn(move || m2.lock_record(1, 1, b"r", Mode::Update, LONG));
    wait_for_waiters(&m, 1);
    // 3 now wants the record 1 holds: a cycle, refused at once
    assert_eq!(m.lock_record(3, 2, b"x", Mode::Update, LONG), Err(LockError::Deadlock));
    m.end_session(3);
    h.join().unwrap().unwrap();
}
