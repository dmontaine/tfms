// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The passphrase-sealed recovery kit file (backups stage 6, `cleanroom/shared/backup-stage6-names.md` rows 20-37 and 115-123).
//! **THE BYTE LAYOUT IS FROZEN the moment one such file exists.**  Offsets from the first byte, integers big-endian:
//!
//! | offset | bytes | what |
//! |---|---|---|
//! | 0 | 8 | `TFMD-KF1` |
//! | 8 | 1 | kdf id `01`: Argon2id version 1.3, parallelism 1, no secret, no associated data, a 32-byte output, the passphrase's bytes |
//! | 9 | 4 | ops (libsodium's `opslimit`) |
//! | 13 | 4 | memory in BYTES (libsodium's `memlimit`) |
//! | 17 | 16 | salt |
//! | 33 | 1 | aead id `01`: XChaCha20-Poly1305 (IETF construction) |
//! | 34 | 24 | nonce |
//! | 58 | n + 16 | ciphertext, then the tag; NOTHING after it |
//!
//! The 58 header bytes are the AEAD's associated data.  The WRITER makes exactly ops 3 and 268,435,456 bytes; the READER accepts ops
//! 3-10 and 256 MiB - 1 GiB in whole MiB, checked BEFORE deriving (a hostile file cannot choose how much memory or time is spent).
//! The plaintext is the plain kit text; the reader takes the one line that begins `WMV-K2-` (or `TFMD-K2-`, a kit made before the rename) and ignores every other line.  The
//! passphrase of the file stays HIDDEN and is typed twice when made (K23): it is human-chosen and could be guessed from a glimpse.
//! The key is derived from the passphrase, used once and wiped; nothing here prints, logs or stores a passphrase, a key or a kit.

use crypto::SecretKey;

// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
pub const MAGIC: &[u8; 8] = b"TFMD-KF1";
pub const HEADER_BYTES: usize = 58;
pub const TAG_BYTES: usize = 16;
/// What the writer makes (libsodium's MODERATE numbers today, frozen as numbers and never by name).
pub const WRITE_OPS: u32 = 3;
pub const WRITE_MEMORY: u32 = 268_435_456;
/// What the reader accepts.
pub const READ_OPS: std::ops::RangeInclusive<u32> = 3..=10;
pub const READ_MEMORY: std::ops::RangeInclusive<u32> = 268_435_456..=1_073_741_824;
/// The most plaintext the writer seals.
pub const PLAIN_MAX: usize = 4096;
/// The largest file the reader reads (`limits` row `backup.kit_file_input`).
pub const FILE_MAX: usize = limits::KIT_FILE_INPUT_BYTES as usize;
/// The longest passphrase (`backup.kit_passphrase_input`) and the shortest made (`backup.kit_passphrase_min`).
pub const PASS_MAX: usize = limits::KIT_PASSPHRASE_INPUT_BYTES as usize;
pub const PASS_MIN_CHARS: usize = limits::KIT_PASSPHRASE_MIN_CHARS as usize;

/// A passphrase in the form used for the key: UTF-8, NFC.  Its memory is wiped when it is dropped; it has no `Debug` or `Display`.
pub struct Passphrase(Vec<u8>);

impl Passphrase {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Passphrase {
    fn drop(&mut self) {
        crypto::wipe(&mut self.0);
    }
}

/// A scalar value the making refuses besides controls: what Unicode 17.0.0 has not assigned, private use and the noncharacters (the
/// compiled table `text::tables::assigned`, made from the pinned `UnicodeData.txt`).
fn refused_when_making(c: char) -> bool {
    !text::tables::is_assigned(c)
}

/// Why a passphrase is not accepted: the sentence to show (never a character of it).
pub fn prepare(raw: &[u8], making: bool) -> Result<Passphrase, String> {
    if raw.len() > PASS_MAX {
        return Err(format!("that passphrase is too long: at most {} bytes", PASS_MAX));
    }
    let s = std::str::from_utf8(raw).map_err(|_| "the passphrase is not UTF-8 text: type it in a UTF-8 terminal".to_string())?;
    if making {
        for c in s.chars() {
            let u = c as u32;
            if u == 0x0D {
                return Err("the passphrase holds a carriage return (a pasted line from another system?): it must be one line of plain characters".to_string());
            }
            if u < 0x20 || (0x7F..=0x9F).contains(&u) {
                return Err("the passphrase holds a control character: it must be plain characters (a pasted newline or escape cannot be part of it)".to_string());
            }
            if refused_when_making(c) {
                return Err("the passphrase holds a character that is unassigned, private-use or a noncharacter in Unicode 17: use ordinary characters".to_string());
            }
        }
    }
    let mut n = text::normalize::nfc(s);
    let count = n.chars().count();
    if making && count < PASS_MIN_CHARS {
        crypto_wipe_string(n);
        return Err(format!("the passphrase is too short: it needs at least {} characters (a few ordinary words make a good one)", PASS_MIN_CHARS));
    }
    let p = Passphrase(n.as_bytes().to_vec());
    n.clear();
    crypto_wipe_string(n);
    Ok(p)
}

fn crypto_wipe_string(s: String) {
    let mut b = s.into_bytes();
    crypto::wipe(&mut b);
}

/// What `open` and `read_header` say.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// Does not start with `TFMD-KF1` (or is too short to be one).
    NotSealed,
    /// A sealed file whose parameters, length or ids this WebMV does not read: the name of the field that differs.
    Field(&'static str),
    /// The system could not make the memory the key derivation needs (MiB).
    Memory(u32),
    /// The AEAD did not open: a wrong passphrase or a damaged file (never told apart).
    Passphrase,
}

impl Refused {
    pub fn message(&self) -> String {
        match self {
            Refused::NotSealed => "not a sealed recovery kit".to_string(),
            Refused::Field(f) => format!("not a sealed recovery kit this WebMV can read ({} differs)", f),
            Refused::Memory(m) => format!("the key cannot be derived here: {} MiB of memory are needed and could not be had; stop the wmv service or use a larger machine", m),
            Refused::Passphrase => "the passphrase is wrong or the file is damaged".to_string(),
        }
    }
}

/// The header's public numbers.
pub struct Header {
    pub ops: u32,
    pub memory: u32,
    pub salt: [u8; 16],
    pub nonce: [u8; 24],
}

/// Reads and checks the header and the length of a whole file BEFORE any key is derived.
pub fn read_header(file: &[u8]) -> Result<Header, Refused> {
    if file.len() < MAGIC.len() || &file[..8] != MAGIC {
        return Err(Refused::NotSealed);
    }
    if file.len() < HEADER_BYTES + TAG_BYTES || file.len() > FILE_MAX {
        return Err(Refused::Field("length"));
    }
    if file[8] != 1 {
        return Err(Refused::Field("key derivation id"));
    }
    let ops = u32::from_be_bytes(file[9..13].try_into().expect("four bytes"));
    let memory = u32::from_be_bytes(file[13..17].try_into().expect("four bytes"));
    if !READ_OPS.contains(&ops) {
        return Err(Refused::Field("ops"));
    }
    if !READ_MEMORY.contains(&memory) || memory % 1_048_576 != 0 {
        return Err(Refused::Field("memory"));
    }
    if file[33] != 1 {
        return Err(Refused::Field("cipher id"));
    }
    Ok(Header { ops, memory, salt: file[17..33].try_into().expect("sixteen bytes"), nonce: file[34..58].try_into().expect("twenty-four bytes") })
}

fn derive(pass: &Passphrase, salt: &[u8; 16], ops: u32, memory: u32) -> Result<SecretKey, Refused> {
    crypto::kit_key(pass.as_bytes(), salt, ops as u64, memory as usize).ok_or(Refused::Memory(memory / 1_048_576))
}

/// Seals `plain` (at most 4,096 bytes) under `pass` with the given salt and nonce: the known-answer test's form, and what `seal` calls.
pub fn seal_with(pass: &Passphrase, plain: &[u8], salt: &[u8; 16], nonce: &[u8; 24]) -> Result<Vec<u8>, Refused> {
    if plain.len() > PLAIN_MAX {
        return Err(Refused::Field("plaintext length"));
    }
    let mut file = Vec::with_capacity(HEADER_BYTES + plain.len() + TAG_BYTES);
    file.extend_from_slice(MAGIC);
    file.push(1);
    file.extend_from_slice(&WRITE_OPS.to_be_bytes());
    file.extend_from_slice(&WRITE_MEMORY.to_be_bytes());
    file.extend_from_slice(salt);
    file.push(1);
    file.extend_from_slice(nonce);
    debug_assert_eq!(file.len(), HEADER_BYTES);
    let key = derive(pass, salt, WRITE_OPS, WRITE_MEMORY)?;
    let sealed = crypto::seal_with_nonce(&key, nonce, &file, plain);
    file.extend_from_slice(&sealed);
    Ok(file)
}

/// Seals `plain` with a fresh random salt and nonce.
pub fn seal(pass: &Passphrase, plain: &[u8]) -> Result<Vec<u8>, Refused> {
    let salt: [u8; 16] = crypto::random_bytes(16).try_into().expect("sixteen bytes");
    let nonce: [u8; 24] = crypto::random_bytes(24).try_into().expect("twenty-four bytes");
    seal_with(pass, plain, &salt, &nonce)
}

/// Opens a whole file with the passphrase: the plaintext (the caller wipes it), or why not.
pub fn open(file: &[u8], pass: &Passphrase) -> Result<Vec<u8>, Refused> {
    let h = read_header(file)?;
    let key = derive(pass, &h.salt, h.ops, h.memory)?;
    crypto::open_with_nonce(&key, &h.nonce, &file[..HEADER_BYTES], &file[HEADER_BYTES..]).map_err(|_| Refused::Passphrase)
}

/// The one line of the plaintext that begins `WMV-K2-` or `TFMD-K2-` (every other line is ignored, forever); none, or more than one, is None.
pub fn key_line(plain: &[u8]) -> Option<&[u8]> {
    let mut found: Option<&[u8]> = None;
    for line in plain.split(|b| *b == b'\n') {
        let t: &[u8] = {
            let mut s = line;
            while let [first, rest @ ..] = s {
                if first.is_ascii_whitespace() {
                    s = rest;
                } else {
                    break;
                }
            }
            while let [rest @ .., last] = s {
                if last.is_ascii_whitespace() {
                    s = rest;
                } else {
                    break;
                }
            }
            s
        };
        if t.starts_with(crate::recovery::PREFIX.as_bytes()) || t.starts_with(crate::recovery::OLD_PREFIX.as_bytes()) {
            if found.is_some() {
                return None;
            }
            found = Some(t);
        }
    }
    found
}

/// What a sealed kit file gave once opened: a key, a line that is no good key (named as a typed one would be), or a wrong passphrase /
/// damaged file.
pub enum Opened {
    Key(crate::recovery::Secret),
    Bad(crate::recovery::FormError, String),
    Passphrase(String),
}

/// `open(O_RDONLY|O_NOFOLLOW|O_CLOEXEC)`, `fstat`: a regular file of at most 8,192 bytes, else refused before a byte is read (row 14).
fn read_file_bytes(path: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let f = std::fs::OpenOptions::new().read(true).custom_flags(0o400000 | 0o2000000).open(path).map_err(|e| format!("{}: {}", path, crate::master::reason(&e)))?;
    let m = f.metadata().map_err(|e| format!("{}: {}", path, crate::master::reason(&e)))?;
    if !m.is_file() || m.len() > FILE_MAX as u64 {
        return Err(format!("{} is not a sealed recovery kit (a sealed kit is a regular file of at most {} bytes)", path, FILE_MAX));
    }
    let mut b = Vec::with_capacity(m.len() as usize);
    f.take(FILE_MAX as u64 + 1).read_to_end(&mut b).map_err(|e| format!("{}: {}", path, crate::master::reason(&e)))?;
    Ok(b)
}

/// Opens the sealed kit file at `path`: the file and its header are checked FIRST (a missing, plain or foreign-parameter file never waits
/// for a passphrase), the passphrase is read once (a wrong one ends the run), the key is derived once.  `Err((exit status, sentence))` is
/// a refusal that is no verdict on the passphrase (exit 1) or a derivation the machine cannot make (exit 2).
pub fn open_path(path: &str) -> Result<Opened, (i32, String)> {
    let mut file = read_file_bytes(path).map_err(|m| (1, m))?;
    if let Err(r) = read_header(&file) {
        return Err((1, r.message()));
    }
    let pass = match entry::reading() {
        Ok(p) => p,
        Err(m) => return Err((1, m)),
    };
    let opened = open(&file, &pass);
    crypto::wipe(&mut file);
    drop(pass);
    match opened {
        Ok(mut plain) => {
            let r = match key_line(&plain) {
                Some(line) => match crate::recovery::decode(line) {
                    Ok(t) => Opened::Key(t),
                    Err(e) => Opened::Bad(e, e.message()),
                },
                None => Opened::Bad(crate::recovery::FormError::form(), "the file opened, but it holds no single recovery key line".to_string()),
            };
            crypto::wipe(&mut plain);
            Ok(r)
        }
        Err(Refused::Passphrase) => Ok(Opened::Passphrase(Refused::Passphrase.message())),
        Err(Refused::Memory(m)) => Err((2, Refused::Memory(m).message())),
        Err(r) => Err((1, r.message())),
    }
}

/// Terminal-or-pipe entry of the passphrase (rows 4, 5, 13, 121): asked TWICE with nothing shown at a terminal when making (three
/// tries), once when reading; from a pipe one line, once.  `Err` is the sentence and whether it is a usage matter (never).
pub mod entry {
    use super::{prepare, Passphrase, PASS_MAX};
    use oslayer::secret::{self, Secret};
    use std::io::Write;

    fn prompt(text: &str) {
        let mut e = std::io::stderr();
        let _ = e.write_all(text.as_bytes());
        let _ = e.flush();
    }

    fn line(buf: &mut [u8; PASS_MAX + 1], text: &str) -> Result<usize, String> {
        prompt(text);
        match secret::read_passphrase_line(buf, PASS_MAX) {
            Secret::Line(n) => Ok(n),
            Secret::End => Err("no passphrase was given: the input ended".to_string()),
            Secret::TooLong => Err(format!("that passphrase is too long: at most {} bytes", PASS_MAX)),
        }
    }

    /// The passphrase for MAKING a file.
    pub fn making() -> Result<Passphrase, String> {
        let mut buf = [0u8; PASS_MAX + 1];
        secret::lock(&buf);
        let r = making_in(&mut buf);
        crypto::wipe(&mut buf);
        r
    }

    fn making_in(buf: &mut [u8; PASS_MAX + 1]) -> Result<Passphrase, String> {
        if !oslayer::is_terminal(0) {
            let n = line(buf, "")?;
            return prepare(&buf[..n], true);
        }
        let mut tries = 0;
        loop {
            tries += 1;
            let n = line(buf, "Choose a passphrase for the sealed kit file (nothing is shown as you type; at least 15 characters): ")?;
            let first = match prepare(&buf[..n], true) {
                Ok(p) => p,
                Err(m) => {
                    if tries >= 3 {
                        return Err(m);
                    }
                    prompt(&format!("{}\n", m));
                    continue;
                }
            };
            let n = line(buf, "Type the passphrase again: ")?;
            match prepare(&buf[..n], true) {
                Ok(second) if crypto::ct_eq(first.as_bytes(), second.as_bytes()) => return Ok(first),
                _ => {
                    if tries >= 3 {
                        return Err("the two passphrases were not the same three times: nothing was made".to_string());
                    }
                    prompt("the two were not the same: start again\n");
                }
            }
        }
    }

    /// The passphrase for READING a file: asked once, no retry loop.
    pub fn reading() -> Result<Passphrase, String> {
        let mut buf = [0u8; PASS_MAX + 1];
        secret::lock(&buf);
        let r = (|| {
            let n = line(&mut buf, if oslayer::is_terminal(0) { "Passphrase of the sealed kit file (nothing is shown as you type): " } else { "" })?;
            prepare(&buf[..n], false)
        })();
        crypto::wipe(&mut buf);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use text::json::{self, Json};

    /// The known answer: made by `cleanroom/shared/kat/make-kat.py` from two independent implementations (the system OpenSSL's
    /// Argon2id and a pure-Python XChaCha20-Poly1305) with libsodium as a third witness.
    fn kat() -> Vec<(String, Json)> {
        let text = include_str!("../../../cleanroom/shared/kat/kat.json");
        let Json::Obj(all) = json::parse(text).expect("kat.json is JSON") else { panic!("kat.json is an object") };
        match all.into_iter().find(|(k, _)| k == "sealed_kit") {
            Some((_, Json::Obj(o))) => o,
            _ => panic!("kat.json has a sealed_kit"),
        }
    }

    fn s(o: &[(String, Json)], k: &str) -> String {
        match o.iter().find(|(n, _)| n == k) {
            Some((_, Json::Str(v))) => v.clone(),
            _ => panic!("{} is a string", k),
        }
    }

    fn unhex(h: &str) -> Vec<u8> {
        (0..h.len() / 2).map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap()).collect()
    }

    #[test]
    fn the_known_answer_is_written_byte_for_byte_and_opens() {
        let k = kat();
        let pass = prepare(s(&k, "passphrase").as_bytes(), true).unwrap();
        let plain = s(&k, "plaintext").into_bytes();
        let salt: [u8; 16] = unhex(&s(&k, "salt_hex")).try_into().unwrap();
        let nonce: [u8; 24] = unhex(&s(&k, "nonce_hex")).try_into().unwrap();
        let want = unhex(&s(&k, "file_hex"));
        assert_eq!(want.len(), 155, "the known answer's length: 58 + 81 + 16");
        assert_eq!(plain.len(), 81);
        let made = seal_with(&pass, &plain, &salt, &nonce).unwrap();
        assert_eq!(made, want, "the writer gives the known answer byte for byte");
        assert_eq!(&made[..58], unhex(&s(&k, "header_hex")).as_slice());
        assert_eq!(open(&want, &pass).unwrap(), plain, "the known answer opens");
    }

    #[test]
    fn the_known_kit_holds_the_one_k2_line_and_it_decodes_to_the_known_secret() {
        let k = kat();
        let pass = prepare(s(&k, "passphrase").as_bytes(), true).unwrap();
        let plain = open(&unhex(&s(&k, "file_hex")), &pass).unwrap();
        let line = key_line(&plain).expect("exactly one TFMD-K2- line");
        assert_eq!(line, s(&k, "recovery_secret_printed").as_bytes());
        let secret = crate::recovery::decode(line).map_err(|e| e.message()).unwrap();
        let text = include_str!("../../../cleanroom/shared/kat/kat.json");
        assert!(text.contains(std::str::from_utf8(secret.data()).unwrap()), "the secret is the recovery_secret vector's");
    }

    #[test]
    fn each_header_byte_flipped_fails_and_so_does_each_body_byte_and_a_wrong_passphrase_gives_one_outcome() {
        let k = kat();
        let pass = prepare(s(&k, "passphrase").as_bytes(), true).unwrap();
        let want = unhex(&s(&k, "file_hex"));
        for i in 0..58 {
            let mut f = want.clone();
            f[i] ^= 1;
            assert!(open(&f, &pass).is_err(), "header byte {} flipped must fail", i);
        }
        // a body byte: the same outcome as a wrong passphrase
        let mut f = want.clone();
        f[100] ^= 1;
        assert_eq!(open(&f, &pass), Err(Refused::Passphrase));
        let other = prepare(b"another passphrase entirely", true).unwrap();
        assert_eq!(open(&want, &other), Err(Refused::Passphrase));
        assert_eq!(Refused::Passphrase.message(), "the passphrase is wrong or the file is damaged");
        // a truncated file and one with a byte after the tag
        assert!(open(&want[..want.len() - 1], &pass).is_err());
        let mut longer = want.clone();
        longer.push(0);
        assert!(open(&longer, &pass).is_err());
    }

    #[test]
    fn ops_and_memory_outside_the_readers_range_are_refused_before_deriving() {
        let k = kat();
        let want = unhex(&s(&k, "file_hex"));
        let started = std::time::Instant::now();
        let edit = |f: &dyn Fn(&mut Vec<u8>)| {
            let mut b = want.clone();
            f(&mut b);
            read_header(&b).map(|_| ()).unwrap_err()
        };
        assert_eq!(edit(&|b| b[9..13].copy_from_slice(&2u32.to_be_bytes())), Refused::Field("ops"));
        assert_eq!(edit(&|b| b[9..13].copy_from_slice(&11u32.to_be_bytes())), Refused::Field("ops"));
        assert_eq!(edit(&|b| b[13..17].copy_from_slice(&(255u32 * 1_048_576).to_be_bytes())), Refused::Field("memory"));
        assert_eq!(edit(&|b| b[13..17].copy_from_slice(&(1_073_741_824u32 + 1_048_576).to_be_bytes())), Refused::Field("memory"));
        assert_eq!(edit(&|b| b[13..17].copy_from_slice(&(268_435_456u32 + 1).to_be_bytes())), Refused::Field("memory"));
        assert_eq!(edit(&|b| b[13..17].copy_from_slice(&u32::MAX.to_be_bytes())), Refused::Field("memory"));
        assert_eq!(edit(&|b| b[8] = 2), Refused::Field("key derivation id"));
        assert_eq!(edit(&|b| b[8] = 0), Refused::Field("key derivation id"));
        assert_eq!(edit(&|b| b[33] = 2), Refused::Field("cipher id"));
        assert_eq!(edit(&|b| b[0] = b'X'), Refused::NotSealed);
        assert_eq!(edit(&|b| b.truncate(73)), Refused::Field("length"));
        assert_eq!(edit(&|b| b.resize(FILE_MAX + 1, 0)), Refused::Field("length"));
        assert!(started.elapsed().as_millis() < 500, "no derivation ran");
        // the accepted edges
        let mut b = want.clone();
        b[9..13].copy_from_slice(&10u32.to_be_bytes());
        b[13..17].copy_from_slice(&1_073_741_824u32.to_be_bytes());
        assert!(read_header(&b).is_ok());
    }

    #[test]
    fn the_sealed_kit_file_at_and_past_the_limit() {
        let mut b = unhex(&s(&kat(), "file_hex"));
        b.resize(FILE_MAX, 0);
        assert!(read_header(&b).is_ok(), "8,192 bytes are read");
        b.push(0);
        assert_eq!(read_header(&b).err(), Some(Refused::Field("length")), "8,193 are not");
        assert_eq!(FILE_MAX as u64, limits::KIT_FILE_INPUT_BYTES);
    }

    #[test]
    fn the_kit_passphrase_at_and_past_the_limits() {
        assert!(prepare(&vec![b'a'; 256], true).is_ok());
        assert!(prepare(&vec![b'a'; 257], true).is_err());
        assert!(prepare(&vec![b'a'; 257], false).is_err());
        assert_eq!(PASS_MAX, 256);
    }

    #[test]
    fn the_kit_passphrase_minimum_at_and_past_the_limit() {
        assert!(prepare("a".repeat(14).as_bytes(), true).err().unwrap().contains("15"));
        assert!(prepare("a".repeat(15).as_bytes(), true).is_ok());
        // characters, not bytes: fourteen four-byte characters are 14
        assert!(prepare("\u{1F600}".repeat(14).as_bytes(), true).is_err());
        assert!(prepare("\u{1F600}".repeat(15).as_bytes(), true).is_ok());
        // reading has no minimum
        assert!(prepare(b"short", false).is_ok());
        assert_eq!(PASS_MIN_CHARS, 15);
    }

    #[test]
    fn the_passphrase_is_normalised_and_its_rules_hold() {
        let composed = "caf\u{e9} au lait is good";
        let decomposed = "cafe\u{301} au lait is good";
        assert_eq!(prepare(composed.as_bytes(), true).unwrap().as_bytes(), prepare(decomposed.as_bytes(), true).unwrap().as_bytes());
        assert_eq!(prepare(decomposed.as_bytes(), false).unwrap().as_bytes(), composed.as_bytes());
        for bad in ["a long enough phrase\r", "a long enough phrase\u{7}", "a long enough\u{85}phrase", "a long enough\u{0}phrase", "a long enough phrase\u{e000}", "a long enough phrase\u{fffe}", "a long enough phrase\u{50000}"] {
            assert!(prepare(bad.as_bytes(), true).is_err(), "{:?}", bad);
        }
        // exactly by Unicode 17.0.0's table: U+20C1 (new in 17.0) is fine, U+0378 (unassigned, in a BMP hole) is not
        assert!(prepare("a long enough phrase\u{20C1}".as_bytes(), true).is_ok());
        assert!(prepare("a long enough phrase\u{378}".as_bytes(), true).is_err());
        assert!(prepare(b"a long enough \xff phrase", true).err().unwrap().contains("UTF-8"));
        let e = prepare(b"a long enough phrase\r", true).err().unwrap();
        assert!(e.contains("carriage return") && !e.contains("long enough"));
        // a phrase may begin and end with a space
        assert!(prepare(b"  spaces count too  ", true).is_ok());
    }

    #[test]
    fn a_round_trip_with_fresh_salt_and_nonce_and_the_one_key_line() {
        let pass = prepare(b"a made-up passphrase for a test", true).unwrap();
        let plain = b"title\nTFMD-K2-ABCD\nthe three uses\n";
        let a = seal(&pass, plain).unwrap();
        let b = seal(&pass, plain).unwrap();
        assert_ne!(a[17..33], b[17..33], "a fresh salt");
        assert_ne!(a[34..58], b[34..58], "a fresh nonce");
        assert_eq!(a.len(), 58 + plain.len() + 16);
        assert_eq!(open(&a, &pass).unwrap(), plain);
        assert_eq!(key_line(plain), Some(&b"TFMD-K2-ABCD"[..]));
        assert_eq!(key_line(b"TFMD-K2-A\nTFMD-K2-B\n"), None);
        assert_eq!(key_line(b"WMV-K2-ABCD\nthe three uses\n"), Some(&b"WMV-K2-ABCD"[..]), "the new prefix");
        assert_eq!(key_line(b"WMV-K2-A\nTFMD-K2-B\n"), None, "two key lines of either prefix are none");
        assert_eq!(key_line(b"TFMD-K1-A\n"), None, "the K1 line is no longer read");
        assert_eq!(key_line(b"nothing\n"), None);
        assert!(seal(&pass, &vec![b'x'; PLAIN_MAX + 1]).is_err());
    }
}
