// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Test group 6 (file part): the file is unreadable without the key, fails cleanly with a wrong
//! key, and a flipped byte is detected.

mod common;
use common::*;
use std::io::{Read, Seek, SeekFrom, Write};
use store::{Batch, Error, Reader, SqlStore, Store};

fn filled(d: &TempDir, rows: usize) {
    let s = SqlStore::create(&d.db(), &test_key(3)).unwrap();
    for chunk in 0..rows / 100 {
        let mut b = Batch::new();
        for i in 0..100 {
            b.put(16, format!("rec{:06}", chunk * 100 + i).as_bytes(), &[b'x'; 300]);
        }
        s.batch(b).unwrap();
    }
}

#[test]
fn file_is_not_plain_sqlite_and_hides_content() {
    let d = TempDir::new("enc");
    let s = SqlStore::create(&d.db(), &test_key(3)).unwrap();
    let mut b = Batch::new();
    b.put(16, b"secret-record-id", b"secret-record-value-text");
    s.batch(b).unwrap();
    drop(s);
    let mut bytes = Vec::new();
    std::fs::File::open(d.db()).unwrap().read_to_end(&mut bytes).unwrap();
    assert!(!bytes.starts_with(b"SQLite format 3"));
    let hay = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(!hay(b"secret-record"));
    assert!(!hay(b"CREATE TABLE"));
    // the write-ahead file (if any is left) is encrypted as well
    if let Ok(w) = std::fs::read(d.path().join("test.tfmd-wal")) {
        assert!(!w.windows(13).any(|x| x == b"secret-record"));
    }
}

#[test]
fn no_key_and_wrong_key_fail_cleanly() {
    let d = TempDir::new("enc");
    filled(&d, 100);
    assert!(matches!(SqlStore::open(&d.db(), None), Err(Error::KeyRequired)));
    assert!(matches!(SqlStore::open(&d.db(), Some(&test_key(4))), Err(Error::WrongKey)));
    // the right key still works afterwards
    let s = SqlStore::open(&d.db(), Some(&test_key(3))).unwrap();
    assert!(s.get(16, b"rec000000").unwrap().is_some());
}

#[test]
fn a_flipped_byte_is_detected() {
    let d = TempDir::new("enc");
    filled(&d, 2000);
    let len = std::fs::metadata(d.db()).unwrap().len();
    assert!(len > 20 * 4096, "database too small for the test: {}", len);
    // flip one byte inside a middle data page
    let off = 10 * 4096 + 1234;
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(d.db()).unwrap();
    f.seek(SeekFrom::Start(off)).unwrap();
    let mut b = [0u8; 1];
    f.read_exact(&mut b).unwrap();
    f.seek(SeekFrom::Start(off)).unwrap();
    f.write_all(&[b[0] ^ 0x01]).unwrap();
    f.sync_all().unwrap();
    drop(f);
    let s = SqlStore::open(&d.db(), Some(&test_key(3))).expect("page 1 is intact, so the file opens");
    match s.integrity_problems() {
        Ok(p) => assert!(!p.is_empty(), "the flipped byte went unnoticed"),
        Err(e) => assert!(matches!(e, Error::Corrupt(_)), "unexpected error {:?}", e),
    }
    // and an ordinary full read hits the bad page as a typed error, not a panic or wrong data
    let r = s.range(16, None, None, store::Direction::Forward, None);
    assert!(matches!(r, Err(Error::Corrupt(_))), "full scan gave {:?}", r.map(|v| v.len()));
}

#[test]
fn a_damaged_first_page_is_refused() {
    let d = TempDir::new("enc");
    filled(&d, 100);
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(d.db()).unwrap();
    f.seek(SeekFrom::Start(100)).unwrap();
    f.write_all(&[0xAA]).unwrap();
    drop(f);
    assert!(SqlStore::open(&d.db(), Some(&test_key(3))).is_err());
}
