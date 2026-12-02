// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The key file, version 2 (`cleanroom/shared/key-rotation-design.md` sections 2 and 11, P1 / P2 / N4 / N6).
//!
//! One authenticated envelope: the whole file is sealed under a key made from the master key, and its clear
//! header is the associated data, so a header changed afterwards fails the open.
//!
//! ```text
//! header (clear, authenticated):  "TFMDKEY\x02" | name length (u16) | the database's name |
//!                                 master_gen (u32) | fingerprint of the master key (16 bytes)
//! body (sealed under the master key):
//!   db_id (32 hex digits)
//!   the database key, the field root, and (the system database's file only) the token key, the
//!   TOTP seal key and the AI provider seal key - each a SLOT LIST: the current slot, an optional next
//!   slot, and the kept-for-reading list - each slot with its OWN generation
//! ```
//!
//! Three counters, named apart (key-rotation-design.md 11 N4): `master_gen` (the master key that sealed this
//! file), `db_key_gen` (the generation of the database key's current slot) and `field_root_gen` (the field
//! root's).  Generation 1 of the field root is today's derived root (`keys::field_root(master)`), stored once by
//! the move: no encrypted value is re-sealed and no field key changes.  After the move nothing derives a root
//! from the master key again.
//!
//! A rewrite is READ BACK and checked before the old file is replaced, and the previous file is kept as
//! `NAME.key.prev` until the next successful open (`install_pending`, `Paths::key_prev`).
//!
//! Version 1 (`TFMDKEY\x01`: the name and the database key wrapped by the master key) is read only by the move
//! (`read_v1`).

use crate::{io, Error, Paths, Result};
use crypto::SecretKey;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
pub(crate) const MAGIC_V1: &[u8; 8] = b"TFMDKEY\x01";
// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
pub(crate) const MAGIC_V2: &[u8; 8] = b"TFMDKEY\x02";
/// The generation of the master key there is today (rotation, built later, raises it).
pub const MASTER_GEN: u32 = 1;
/// The generation of every key a move or a creation writes first.
pub const FIRST_GEN: u32 = 1;

/// One key with the generation it was made in.
#[derive(Clone)]
pub struct Slot {
    pub gen: u32,
    pub key: SecretKey,
}

/// The slots of one kind of key: the one in use, one that is being brought in, and the older ones kept for
/// reading what they sealed.
#[derive(Clone)]
pub struct Slots {
    pub current: Slot,
    pub next: Option<Slot>,
    pub kept: Vec<Slot>,
}

impl Slots {
    pub fn first(key: SecretKey) -> Slots {
        Slots { current: Slot { gen: FIRST_GEN, key }, next: None, kept: Vec::new() }
    }

    pub fn gen(&self) -> u32 {
        self.current.gen
    }

    pub fn key(&self) -> &SecretKey {
        &self.current.key
    }
}

/// The keys only the system database's key file holds (generation 1 = what each was derived as from the master
/// key before the key file held them).
#[derive(Clone)]
pub struct SystemKeys {
    pub token: Slots,
    pub totp: Slots,
    pub ai: Slots,
}

impl SystemKeys {
    /// Generation 1 as every build before this one derived it from the master key: a token a person holds, a
    /// second-factor secret and a provider's key sealed under them still open.
    pub fn derived(master: &SecretKey) -> SystemKeys {
        let d = |label: &[u8]| Slots::first(SecretKey::from_bytes(&crypto::keyed_hash(master, label)));
        // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
        SystemKeys { token: d(b"tfmd token hash key v1"), totp: d(b"tfmd totp seal key v1"), ai: d(b"tfmd ai provider key seal v1") }
    }

    pub fn random() -> SystemKeys {
        SystemKeys { token: Slots::first(SecretKey::generate()), totp: Slots::first(SecretKey::generate()), ai: Slots::first(SecretKey::generate()) }
    }

    /// True when any of the three has a `next` slot (an after-theft rotation's new system keys, written and not yet promoted).
    pub fn has_next(&self) -> bool {
        self.token.next.is_some() || self.totp.next.is_some() || self.ai.next.is_some()
    }

    /// Writes a new random key into the `next` slot of each of the three (generation = current + 1) when none has one: an after-theft
    /// rotation's new system keys.  A `next` slot once written is only ever promoted, so one that exists is left as it is.
    pub fn make_next(&mut self) {
        for s in [&mut self.token, &mut self.totp, &mut self.ai] {
            if s.next.is_none() {
                s.next = Some(Slot { gen: s.current.gen + 1, key: SecretKey::generate() });
            }
        }
    }

    /// Promotes every `next` slot: it becomes `current`, the key it replaces moves to `kept` (kept ascending and unique) - for reading what
    /// it sealed until the rows are sealed again (TOTP, providers) or the last token that names it ends (tokens).  True when anything moved.
    pub fn promote_next(&mut self) -> bool {
        let mut moved = false;
        for s in [&mut self.token, &mut self.totp, &mut self.ai] {
            if let Some(n) = s.next.take() {
                let old = std::mem::replace(&mut s.current, n);
                s.kept.retain(|k| k.gen != old.gen);
                s.kept.push(old);
                s.kept.sort_by_key(|k| k.gen);
                moved = true;
            }
        }
        moved
    }
}

impl Slots {
    /// The key of generation `gen`: the current one or a kept one (never `next`: it is not in use yet).
    pub fn key_of_gen(&self, gen: u32) -> Option<&SecretKey> {
        if self.current.gen == gen {
            return Some(&self.current.key);
        }
        self.kept.iter().find(|k| k.gen == gen).map(|k| &k.key)
    }
}

/// A key file, version 2, as it is in memory.
#[derive(Clone)]
pub struct KeyFile {
    /// The name the database had when the file was made (a renamed database keeps the keys it was made with).
    pub name: String,
    pub master_gen: u32,
    pub master_fp: [u8; 16],
    pub db_id: String,
    pub db_key: Slots,
    pub field_root: Slots,
    pub system: Option<SystemKeys>,
}

/// The fingerprint of a master key: 16 bytes of a keyed hash of a fixed text (it shows nothing of the key).
pub fn fingerprint(master: &SecretKey) -> [u8; 16] {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    let h = crypto::keyed_hash(master, b"tfmd master key fingerprint v1");
    <[u8; 16]>::try_from(&h[..16]).expect("16 bytes")
}

/// The fingerprint as the 8 hex digits an administrator is shown.
pub fn fingerprint_text(fp: &[u8; 16]) -> String {
    crypto::to_hex(&fp[..4])
}

fn seal_key(master: &SecretKey) -> SecretKey {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    SecretKey::from_bytes(&crypto::keyed_hash(master, b"tfmd key file v2 seal"))
}

impl KeyFile {
    /// A new key file for a database being made: a random database key and a random field root of generation 1
    /// (and, for the system database, random system keys).
    pub fn create(name: &str, master: &SecretKey, db_id: &str, system: bool) -> KeyFile {
        KeyFile::create_at(name, master, db_id, system, MASTER_GEN)
    }

    /// As `create`, for a master key that is generation `master_gen` (a database made after a rotation is made under the master in use, with
    /// the number of that master: the database key and the field root are random and new, generation 1 of their own).
    pub fn create_at(name: &str, master: &SecretKey, db_id: &str, system: bool, master_gen: u32) -> KeyFile {
        KeyFile {
            name: name.to_string(),
            master_gen,
            master_fp: fingerprint(master),
            db_id: db_id.to_string(),
            db_key: Slots::first(SecretKey::generate()),
            field_root: Slots::first(SecretKey::generate()),
            system: system.then(SystemKeys::random),
        }
    }

    /// What the move writes for a database that has the key file of version 1: the database key it has, and
    /// generation 1 of the field root and of the system keys as they were DERIVED from the master key until now.
    pub fn from_v1(name: &str, master: &SecretKey, db_id: &str, db_key: &SecretKey, system: bool) -> KeyFile {
        KeyFile {
            name: name.to_string(),
            master_gen: MASTER_GEN,
            master_fp: fingerprint(master),
            db_id: db_id.to_string(),
            db_key: Slots::first(db_key.clone()),
            field_root: Slots::first(crate::keys::field_root(master)),
            system: system.then(|| SystemKeys::derived(master)),
        }
    }

    pub fn db_key_gen(&self) -> u32 {
        self.db_key.gen()
    }

    pub fn field_root_gen(&self) -> u32 {
        self.field_root.gen()
    }

    fn header(&self) -> Vec<u8> {
        let name = self.name.as_bytes();
        let n = name.len().min(u16::MAX as usize);
        let mut h = MAGIC_V2.to_vec();
        h.extend_from_slice(&(n as u16).to_be_bytes());
        h.extend_from_slice(&name[..n]);
        h.extend_from_slice(&self.master_gen.to_be_bytes());
        h.extend_from_slice(&self.master_fp);
        h
    }

    fn body(&self) -> Vec<u8> {
        fn slot(out: &mut Vec<u8>, s: &Slot) {
            out.extend_from_slice(&s.gen.to_be_bytes());
            out.extend_from_slice(s.key.as_bytes());
        }
        fn slots(out: &mut Vec<u8>, s: &Slots) {
            slot(out, &s.current);
            match &s.next {
                Some(n) => {
                    out.push(1);
                    slot(out, n);
                }
                None => out.push(0),
            }
            out.extend_from_slice(&(s.kept.len() as u32).to_be_bytes());
            for k in &s.kept {
                slot(out, k);
            }
        }
        let mut b = Vec::new();
        b.extend_from_slice(self.db_id.as_bytes());
        slots(&mut b, &self.db_key);
        slots(&mut b, &self.field_root);
        match &self.system {
            Some(s) => {
                b.push(1);
                slots(&mut b, &s.token);
                slots(&mut b, &s.totp);
                slots(&mut b, &s.ai);
            }
            None => b.push(0),
        }
        b
    }

    /// The bytes of the file: the clear header and the sealed body.
    pub fn encode(&self, master: &SecretKey) -> Vec<u8> {
        let mut v = self.header();
        let sealed = crypto::seal(&seal_key(master), &self.header(), &self.body());
        v.extend_from_slice(&sealed);
        v
    }

    /// As `encode`, with the nonce GIVEN: for the known answers (`cleanroom/shared/kat/kat.json`, `key_file_v2`) only - every file written
    /// for real uses a fresh random nonce.
    pub fn encode_with_nonce(&self, master: &SecretKey, nonce: &[u8; crypto::NONCE_BYTES]) -> Vec<u8> {
        let mut v = self.header();
        v.extend_from_slice(nonce);
        v.extend_from_slice(&crypto::seal_with_nonce(&seal_key(master), nonce, &self.header(), &self.body()));
        v
    }

    /// True when the two hold the same names, ids, generations and key bytes.
    pub fn same_as(&self, other: &KeyFile) -> bool {
        self.header() == other.header() && crypto::ct_eq(&self.body(), &other.body())
    }

    /// Reads a key file of version 2 from its bytes.  Err names what is wrong: the file is damaged, or the master
    /// key is not the one that sealed it (with the fingerprint the file names).
    pub fn decode(bytes: &[u8], master: &SecretKey) -> Result<KeyFile> {
        let bad = |m: &str| Error::KeyFile(format!("the key file is damaged ({})", m));
        let rest = bytes.strip_prefix(MAGIC_V2.as_slice()).ok_or_else(|| bad("not a version 2 key file"))?;
        let n = u16::from_be_bytes(rest.get(..2).ok_or_else(|| bad("cut short"))?.try_into().map_err(|_| bad("cut short"))?) as usize;
        let name = String::from_utf8(rest.get(2..2 + n).ok_or_else(|| bad("cut short"))?.to_vec()).map_err(|_| bad("the name"))?;
        let after = &rest[2 + n..];
        let master_gen = u32::from_be_bytes(after.get(..4).ok_or_else(|| bad("cut short"))?.try_into().map_err(|_| bad("cut short"))?);
        let master_fp = <[u8; 16]>::try_from(after.get(4..20).ok_or_else(|| bad("cut short"))?).map_err(|_| bad("cut short"))?;
        let header_len = 8 + 2 + n + 4 + 16;
        let (header, sealed) = (&bytes[..header_len], &bytes[header_len..]);
        let body = crypto::open(&seal_key(master), header, sealed).map_err(|_| {
            if master_fp != fingerprint(master) {
                Error::KeyFile(format!(
                    "the master key does not open the key file: it was sealed under master key generation {} (fingerprint {}) and this master key's fingerprint is {}",
                    master_gen,
                    fingerprint_text(&master_fp),
                    fingerprint_text(&fingerprint(master))
                ))
            } else {
                Error::KeyFile("the key file does not authenticate: it was changed, or it is damaged".into())
            }
        })?;
        let mut r = Cur { b: &body, at: 0 };
        let db_id = String::from_utf8(r.take(32).ok_or_else(|| bad("the id"))?.to_vec()).map_err(|_| bad("the id"))?;
        if !crate::keys::is_id(&db_id) {
            return Err(bad("the id is not 32 hex digits"));
        }
        let db_key = r.slots().ok_or_else(|| bad("the database key"))?;
        let field_root = r.slots().ok_or_else(|| bad("the field root"))?;
        let system = match r.take(1).ok_or_else(|| bad("the system keys"))?[0] {
            0 => None,
            1 => Some(SystemKeys {
                token: r.slots().ok_or_else(|| bad("the token key"))?,
                totp: r.slots().ok_or_else(|| bad("the TOTP seal key"))?,
                ai: r.slots().ok_or_else(|| bad("the AI provider seal key"))?,
            }),
            _ => return Err(bad("the system keys")),
        };
        if r.at != body.len() {
            return Err(bad("trailing bytes"));
        }
        Ok(KeyFile { name, master_gen, master_fp, db_id, db_key, field_root, system })
    }
}

struct Cur<'a> {
    b: &'a [u8],
    at: usize,
}

impl Cur<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
    fn slot(&mut self) -> Option<Slot> {
        let gen = self.u32()?;
        let key = SecretKey::from_slice(self.take(32)?)?;
        Some(Slot { gen, key })
    }
    fn slots(&mut self) -> Option<Slots> {
        let current = self.slot()?;
        let next = match self.take(1)?[0] {
            0 => None,
            1 => Some(self.slot()?),
            _ => return None,
        };
        let n = self.u32()? as usize;
        if n > limits::KEY_KEPT_SLOTS as usize {
            return None;
        }
        let mut kept = Vec::new();
        for _ in 0..n {
            kept.push(self.slot()?);
        }
        Some(Slots { current, next, kept })
    }
}

/// The version of the key file at `path`: 1 or 2 (from its first bytes only).
pub fn version_of(bytes: &[u8]) -> Option<u32> {
    if bytes.starts_with(MAGIC_V1) {
        Some(1)
    } else if bytes.starts_with(MAGIC_V2) {
        Some(2)
    } else {
        None
    }
}

fn read_bytes(paths: &Paths) -> Result<Vec<u8>> {
    std::fs::read(&paths.key).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { Error::Missing(paths.key.clone()) } else { io(e) })
}

/// Reads a key file of version 1 (the name it records and the database key): the move's and the restore of
/// old files' reader.
pub fn read_v1(paths: &Paths, master: &SecretKey) -> Result<(String, SecretKey)> {
    let v = read_bytes(paths)?;
    read_v1_bytes(&v, master)
}

pub fn read_v1_bytes(v: &[u8], master: &SecretKey) -> Result<(String, SecretKey)> {
    let bad = || Error::KeyFile("the key file is damaged".into());
    let rest = v.strip_prefix(MAGIC_V1.as_slice()).ok_or_else(bad)?;
    let n = u16::from_be_bytes(rest.get(..2).ok_or_else(bad)?.try_into().map_err(|_| bad())?) as usize;
    let name = String::from_utf8_lossy(rest.get(2..2 + n).ok_or_else(bad)?).into_owned();
    let wrapped = rest.get(2 + n..).ok_or_else(bad)?;
    let key = crypto::unwrap_key(master, wrapped).map_err(|_| Error::KeyFile("the master key does not open the key file".into()))?;
    Ok((name, key))
}

/// The id (8 lower-case hexadecimal characters) of the master key a version 2 key file names in its clear header; None when it
/// is not a readable version 2 file.  Public information (the manifests carry it): it tells a key file of another installation.
pub fn master_id_in(bytes: &[u8]) -> Option<String> {
    let rest = bytes.strip_prefix(MAGIC_V2.as_slice())?;
    let n = u16::from_be_bytes(rest.get(..2)?.try_into().ok()?) as usize;
    let after = rest.get(2 + n..)?;
    let fp = <[u8; 16]>::try_from(after.get(4..20)?).ok()?;
    Some(fingerprint_text(&fp))
}

/// The clear header of a version 2 key file: the name, the generation and the 16-byte fingerprint of the master key that sealed it
/// (public information; None when it is not a readable version 2 file).
pub fn header_of(bytes: &[u8]) -> Option<(String, u32, [u8; 16])> {
    let rest = bytes.strip_prefix(MAGIC_V2.as_slice())?;
    let n = u16::from_be_bytes(rest.get(..2)?.try_into().ok()?) as usize;
    let name = String::from_utf8(rest.get(2..2 + n)?.to_vec()).ok()?;
    let after = rest.get(2 + n..)?;
    let gen = u32::from_be_bytes(after.get(..4)?.try_into().ok()?);
    let fp = <[u8; 16]>::try_from(after.get(4..20)?).ok()?;
    Some((name, gen, fp))
}

impl KeyFile {
    /// This key file as it is after a rotation: sealed by `master` as generation `gen` (the header names both; every key in the body
    /// is what it was).  Nothing else changes.
    pub fn resealed(&self, master: &SecretKey, gen: u32) -> KeyFile {
        let mut k = self.clone();
        k.master_gen = gen;
        k.master_fp = fingerprint(master);
        k
    }
}

/// Re-seals the key file at `paths` (sealed now by `old`) under `new` as generation `gen`: made beside it, read back, the old one kept
/// as `NAME.key.prev`, the new one renamed over it (`rewrite`).  Returns the key file as written.
pub fn rewrap(paths: &Paths, old: &SecretKey, new: &SecretKey, gen: u32) -> Result<KeyFile> {
    let kf = read_v2(paths, old)?.resealed(new, gen);
    rewrite(paths, new, &kf)?;
    Ok(kf)
}

/// Removes the kept (older) system keys of the system database's key file that nothing needs any more (`token`: no token, refresh token, code,
/// device code or client secret names it; `totp` / `ai`: every row is sealed under the current key) and rewrites the file.  Returns the
/// file as it is afterwards.
pub fn drop_kept_system(paths: &Paths, master: &SecretKey, token: bool, totp: bool, ai: bool) -> Result<KeyFile> {
    let mut kf = read_v2(paths, master)?;
    if let Some(s) = kf.system.as_mut() {
        if token {
            s.token.kept.clear();
        }
        if totp {
            s.totp.kept.clear();
        }
        if ai {
            s.ai.kept.clear();
        }
    }
    rewrite(paths, master, &kf)?;
    drop_prev(paths);
    Ok(kf)
}

/// The name a key file of either version records (None when it cannot be read).
pub fn recorded_name(bytes: &[u8]) -> Option<String> {
    let rest = bytes.strip_prefix(MAGIC_V1.as_slice()).or_else(|| bytes.strip_prefix(MAGIC_V2.as_slice()))?;
    let n = u16::from_be_bytes(rest.get(..2)?.try_into().ok()?) as usize;
    String::from_utf8(rest.get(2..2 + n)?.to_vec()).ok()
}

/// What a key file is, whichever version it is: the database key (and a version 2 file's whole content).
pub enum Read {
    V1 { name: String, db_key: SecretKey },
    V2(Box<KeyFile>),
}

impl Read {
    pub fn db_key(&self) -> &SecretKey {
        match self {
            Read::V1 { db_key, .. } => db_key,
            Read::V2(k) => k.db_key.key(),
        }
    }
}

/// Reads the key file of `paths`, of either version, with the master key.
pub fn read_any(paths: &Paths, master: &SecretKey) -> Result<Read> {
    let v = read_bytes(paths)?;
    match version_of(&v) {
        Some(1) => read_v1_bytes(&v, master).map(|(name, db_key)| Read::V1 { name, db_key }),
        Some(_) => KeyFile::decode(&v, master).map(|k| Read::V2(Box::new(k))),
        None => Err(Error::KeyFile("the key file is damaged".into())),
    }
}

/// Reads a key file of version 2; a file of version 1 is refused naming the move.
pub fn read_v2(paths: &Paths, master: &SecretKey) -> Result<KeyFile> {
    match read_any(paths, master)? {
        Read::V2(k) => Ok(*k),
        Read::V1 { .. } => Err(Error::KeyFile(format!(
            "{} is a version 1 key file: the database is not moved to the current storage format yet (`wmv db migrate {}`)",
            paths.key.display(),
            paths.base.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        ))),
    }
}

/// Writes a NEW key file (mode 0600, `O_EXCL`), fsynced: the creation of a database.
pub fn write_new(paths: &Paths, master: &SecretKey, kf: &KeyFile) -> Result<()> {
    let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&paths.key).map_err(io)?;
    f.write_all(&kf.encode(master)).and_then(|_| f.sync_all()).map_err(io)
}

/// `NAME.key.new`: where a rewrite is made before it replaces the key file.
pub fn new_path(paths: &Paths) -> PathBuf {
    with(&paths.key, ".new")
}

/// `NAME.key.prev`: the previous key file, kept after a rewrite until the next successful open.
pub fn prev_path(paths: &Paths) -> PathBuf {
    with(&paths.key, ".prev")
}

fn with(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn sync_dir(p: &Path) -> Result<()> {
    let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    std::fs::File::open(dir).and_then(|d| d.sync_all()).map_err(io)
}

/// Writes `NAME.key.new` (mode 0600; one left by a crash is replaced), fsynced, then READS IT BACK with the master
/// key and checks it is what was meant (key-rotation-design.md 11 N6).  The key file in place is not touched.
pub fn write_pending(paths: &Paths, master: &SecretKey, kf: &KeyFile) -> Result<()> {
    let np = new_path(paths);
    match std::fs::remove_file(&np) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(e)),
    }
    let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&np).map_err(io)?;
    f.write_all(&kf.encode(master)).and_then(|_| f.sync_all()).map_err(io)?;
    drop(f);
    let back = std::fs::read(&np).map_err(io)?;
    let read = KeyFile::decode(&back, master).map_err(|e| Error::Move(format!("the new key file {} did not read back: {}", np.display(), e)))?;
    if !read.same_as(kf) {
        return Err(Error::Move(format!("the new key file {} reads back as another key file than the one written", np.display())));
    }
    sync_dir(&np)
}

/// Puts the pending `NAME.key.new` in place of the key file: the key file in place is first kept as
/// `NAME.key.prev` (a copy, made whole before anything is replaced), then the new one is renamed over it.
pub fn install_pending(paths: &Paths) -> Result<()> {
    let (np, pp) = (new_path(paths), prev_path(paths));
    let old = std::fs::read(&paths.key).map_err(io)?;
    let tmp = with(&pp, ".tmp");
    let _ = std::fs::remove_file(&tmp);
    {
        let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).map_err(io)?;
        f.write_all(&old).and_then(|_| f.sync_all()).map_err(io)?;
    }
    std::fs::rename(&tmp, &pp).map_err(io)?;
    sync_dir(&pp)?;
    std::fs::rename(&np, &paths.key).map_err(io)?;
    sync_dir(&paths.key)
}

/// Rewrites the key file: the new one is made beside it and read back, the old one is kept as `NAME.key.prev`, and
/// the new one takes its place.  (A caller that rewrites a key file opens the database with it before it
/// goes on, and the next successful open removes `.key.prev`.)
pub fn rewrite(paths: &Paths, master: &SecretKey, kf: &KeyFile) -> Result<()> {
    write_pending(paths, master, kf)?;
    install_pending(paths)
}

/// Removes `NAME.key.prev` (the next successful open's doing); nothing there is not an error.
pub fn drop_prev(paths: &Paths) {
    let _ = std::fs::remove_file(prev_path(paths));
}
