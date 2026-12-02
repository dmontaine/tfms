// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The recovery secret K2 and its lock (backups stage 5 as changed by `cleanroom/shared/recovery-k2-names.md`, rows K1-K10).
//! THE FORMS ARE FROZEN the moment the first kit is printed.
//!
//! The recovery SECRET is 115 random bits written as 23 Crockford characters and two check characters (25 typed characters, five
//! groups of five; on paper `WMV-K2-` and the 29 characters with their hyphens = 36; a kit printed before the product was renamed has `TFMD-K2-`, 37, and is still read).  It is not the master key: it UNLOCKS it
//! through a 134-byte LOCK carried in every backup's manifest and in `DATA/recovery.lock`:
//!
//! - K, the 32-byte Argon2id output of the 23 characters (their 23 upper-case ASCII bytes) and the lock's salt, ops and memory;
//! - the kit id is `keyed_hash(K, "tfmd recovery kit id v1")[..4]`, the lock's AEAD key `keyed_hash(K, "tfmd recovery lock key v1")`;
//! - the lock seals the master key with XChaCha20-Poly1305, its 86 header bytes the associated data.
//!
//! The check is the built GF(32) rule (x^5 + x^2 + 1): over the 25 values in order `s0 ^= v; s1 = xtime(s1) ^ v`, valid when both are 2.
//! A single wrong character is NAMED by its group (the bad position is `24 - log2(e1 / e0)`); a swap or two mistakes are `checksum`.
//!
//! Nothing here prints, logs or stores a secret: the types holding one have no `Debug` or `Display`, every buffer made from typed text
//! is wiped, and an error says WHAT is wrong (a reason, a group's number), never a character typed.

use crate::keyfile;
use crypto::SecretKey;

/// Crockford's base 32 (no I, L, O, U).
pub const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// The printed form begins with this.
pub const PREFIX: &str = "WMV-K2-";
/// What a kit printed before the product was renamed begins with: still read (paper lasts), never printed.
pub const OLD_PREFIX: &str = "TFMD-K2-";
/// The secret's random characters.
pub const DATA_LEN: usize = 23;
/// The typed secret: the data and two check characters.
pub const TYPED_LEN: usize = 25;
/// The printed line: the prefix and 25 characters in 5 groups of 5 with 4 hyphens.
pub const PRINTED_LEN: usize = 36;
/// The lock, in bytes.
pub const LOCK_LEN: usize = 134;
/// The lock's header, which is the associated data.
pub const HEADER_LEN: usize = 86;
/// The lock's magic.
// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
pub const LOCK_MAGIC: &[u8; 8] = b"TFMD-RL1";
/// What the writer makes (Argon2id, passes and memory in BYTES): frozen as numbers, never by a library's name.
pub const WRITE_OPS: u32 = 3;
pub const WRITE_MEMORY: u32 = 67_108_864;
/// What a reader accepts, checked BEFORE deriving (a hostile lock cannot choose how much time or memory is spent).
pub const READ_OPS: std::ops::RangeInclusive<u32> = 3..=10;
pub const READ_MEMORY: std::ops::RangeInclusive<u32> = 67_108_864..=1_073_741_824;
/// The label of the proof `--mark-kept` gives (with the kit's id and a nonce): a keyed hash under K.
// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
pub const PROOF_LABEL: &[u8] = b"tfmd kit proof v2";
// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
const KIT_ID_LABEL: &[u8] = b"tfmd recovery kit id v1";
// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
const LOCK_KEY_LABEL: &[u8] = b"tfmd recovery lock key v1";

/// What is wrong with a typed secret (`reason` of the `--verify` answer).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reason {
    /// Not a recovery secret's shape (length, characters, `U`).
    Form,
    /// One group does not check: its number is given.
    Group,
    /// A swap, or two or more mistakes: it does not check as a whole.
    Checksum,
    /// A well-formed secret of another installation (or not the one this installation holds).
    OtherKey,
}

impl Reason {
    pub fn word(&self) -> &'static str {
        match self {
            Reason::Form => "form",
            Reason::Group => "group",
            Reason::Checksum => "checksum",
            Reason::OtherKey => "other_key",
        }
    }
}

/// A typed secret that could not be read: why, and for `Group` which group (1 to 5).  It holds no character of the input.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FormError {
    pub reason: Reason,
    pub group: Option<u8>,
}

impl FormError {
    pub fn form() -> FormError {
        FormError { reason: Reason::Form, group: None }
    }
    pub fn group(n: usize) -> FormError {
        FormError { reason: Reason::Group, group: Some(n as u8) }
    }
    pub fn checksum() -> FormError {
        FormError { reason: Reason::Checksum, group: None }
    }
    /// The sentence the commands print: it names the recovery key and the group's number, never the input.
    pub fn message(&self) -> String {
        match (self.reason, self.group) {
            (Reason::Group, Some(g)) => format!("the recovery key is mistyped: group {} of 5 does not check", g),
            (Reason::Checksum, _) => "the recovery key is mistyped: it does not check as a whole (two mistakes, or two characters swapped): type all five groups again".to_string(),
            (Reason::OtherKey, _) => "that is a recovery key, but not the one of this installation".to_string(),
            _ => "that is not a recovery key: it is WMV-K2- and 25 characters (0-9 and A-Z but I, L, O, U) in 5 groups of 5, on one line".to_string(),
        }
    }
}

/// A recovery secret: its 23 random characters (upper-case ASCII, the Argon2id password) - never the two check characters.  No `Debug`, no
/// `Display`; its memory is wiped when it is dropped.
pub struct Secret {
    data: [u8; DATA_LEN],
}

impl Drop for Secret {
    fn drop(&mut self) {
        crypto::wipe(&mut self.data);
    }
}

impl Clone for Secret {
    fn clone(&self) -> Secret {
        Secret { data: self.data }
    }
}

impl Secret {
    /// A new secret: 15 random bytes, their top 115 bits.
    pub fn generate() -> Secret {
        let mut b = crypto::random_bytes(15);
        let s = Secret::from_bytes15(&b);
        crypto::wipe(&mut b);
        s
    }

    /// The secret of 15 bytes: their top 115 bits, most significant first, as 23 symbols.
    pub fn from_bytes15(b: &[u8]) -> Secret {
        let mut data = [0u8; DATA_LEN];
        for (i, d) in data.iter_mut().enumerate() {
            let mut v = 0u8;
            for k in 0..5 {
                let pos = i * 5 + k;
                v = (v << 1) | ((b.get(pos / 8).copied().unwrap_or(0) >> (7 - pos % 8)) & 1);
            }
            *d = ALPHABET[v as usize];
        }
        Secret { data }
    }

    /// The secret of 23 characters of the alphabet (a stored one read back); None for anything else.
    pub fn from_data(d: &[u8]) -> Option<Secret> {
        if d.len() != DATA_LEN || !d.iter().all(|c| ALPHABET.contains(c)) {
            return None;
        }
        let mut data = [0u8; DATA_LEN];
        data.copy_from_slice(d);
        Some(Secret { data })
    }

    /// The 23 canonical bytes (the Argon2id password).
    pub fn data(&self) -> &[u8; DATA_LEN] {
        &self.data
    }

    /// The 23 values and their 2 check characters: the 25 typed characters.
    fn typed25(&self) -> [u8; TYPED_LEN] {
        let mut v = [0u8; DATA_LEN];
        for (x, c) in v.iter_mut().zip(self.data.iter()) {
            *x = ALPHABET.iter().position(|a| a == c).unwrap_or(0) as u8;
        }
        let [a, b] = check_values(&v);
        let mut out = [0u8; TYPED_LEN];
        out[..DATA_LEN].copy_from_slice(&self.data);
        out[DATA_LEN] = ALPHABET[a as usize];
        out[DATA_LEN + 1] = ALPHABET[b as usize];
        out
    }

    /// The paper: `WMV-K2-` and 5 groups of 5.  Its memory is wiped when it is dropped.
    pub fn paper(&self) -> Printed {
        let mut t = self.typed25();
        let mut line = PREFIX.as_bytes().to_vec();
        for (i, c) in t.iter().enumerate() {
            if i > 0 && i % 5 == 0 {
                line.push(b'-');
            }
            line.push(*c);
        }
        crypto::wipe(&mut t);
        Printed { line }
    }
}

/// The secret made for printing: the one line.  Its memory is wiped when it is dropped.
pub struct Printed {
    line: Vec<u8>,
}

impl Printed {
    /// The key on one line (37 characters).
    pub fn line(&self) -> &str {
        std::str::from_utf8(&self.line).unwrap_or("")
    }
}

impl Drop for Printed {
    fn drop(&mut self) {
        crypto::wipe(&mut self.line);
    }
}

// ---- GF(32) ------------------------------------------------------------------------------------------------------------------------

/// Multiplication by x in GF(32), x^5 + x^2 + 1: shift left; when bit 5 comes out, xor 0x25 (the test is on the SHIFTED value).
fn xtime(a: u8) -> u8 {
    let t = a << 1;
    if t & 0x20 != 0 {
        t ^ 0x25
    } else {
        t
    }
}

/// x^i (i 0-30) and the logarithms to the base x.
fn tables() -> ([u8; 31], [u8; 32]) {
    let (mut exp, mut log) = ([0u8; 31], [0u8; 32]);
    let mut a = 1u8;
    for (i, e) in exp.iter_mut().enumerate() {
        *e = a;
        log[a as usize] = i as u8;
        a = xtime(a);
    }
    (exp, log)
}

fn gf_div(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        return 0;
    }
    let (exp, log) = tables();
    exp[(log[a as usize] as usize + 31 - log[b as usize] as usize) % 31]
}

/// The two check values of 23 data values: both sums over the 25 values must be 2.
fn check_values(d: &[u8; DATA_LEN]) -> [u8; 2] {
    let (mut s0, mut s1) = (0u8, 0u8);
    for v in d {
        s0 ^= v;
        s1 = xtime(s1) ^ v;
    }
    // the two check characters come last: the data's weights in s1 are those of two more steps
    let t1 = xtime(xtime(s1));
    // v23 * x ^ v24 and v23 ^ v24 must make s0 and s1 both 2
    let a = gf_div(s0 ^ t1, 3);
    let b = s0 ^ 2 ^ a;
    [a, b]
}

/// The arithmetic check over 25 values: Ok, or the group of the one wrong character, or `checksum`.
fn check_typed(v: &[u8; TYPED_LEN]) -> Result<(), FormError> {
    let (mut s0, mut s1) = (0u8, 0u8);
    for x in v {
        s0 ^= x;
        s1 = xtime(s1) ^ x;
    }
    if s0 == 2 && s1 == 2 {
        return Ok(());
    }
    let (e0, e1) = (s0 ^ 2, s1 ^ 2);
    if e0 != 0 && e1 != 0 {
        let (_, log) = tables();
        let l = log[gf_div(e1, e0) as usize] as usize;
        if l <= 24 {
            return Err(FormError::group((24 - l) / 5 + 1));
        }
    }
    Err(FormError::checksum())
}

// ---- reading what is typed -----------------------------------------------------------------------------------------------------------

/// The value of one typed character: case-blind, `I` and `L` read as 1, `O` as 0; `U` and anything else outside the alphabet: None.
fn value_of(b: u8) -> Option<u8> {
    let c = match b.to_ascii_uppercase() {
        b'I' | b'L' => b'1',
        b'O' => b'0',
        x => x,
    };
    ALPHABET.iter().position(|a| *a == c).map(|p| p as u8)
}

/// Reads a typed recovery secret.  Case-blind; spaces and `-` are dropped; then exactly 25 characters, or 30 beginning `WMVK2` (31 beginning `TFMDK2`, a kit printed before the rename); `I`
/// `L` read as 1, `O` as 0, `U` is refused.  The arithmetic check names the group of one wrong character.
pub fn decode(input: &[u8]) -> Result<Secret, FormError> {
    let mut flat: Vec<u8> = Vec::with_capacity(input.len().min(64));
    for &b in input {
        if b == b'-' || b.is_ascii_whitespace() {
            continue;
        }
        if !b.is_ascii_alphanumeric() || flat.len() > 40 {
            crypto::wipe(&mut flat);
            return Err(FormError::form());
        }
        flat.push(b.to_ascii_uppercase());
    }
    let r = (|| {
        let body: &[u8] = match flat.len() {
            TYPED_LEN => &flat,
            30 if flat.starts_with(b"WMVK2") => &flat[5..],
            // historical identifier (the project was "tfmd"); kept: a recovery kit printed on paper under the old name must still be read
            31 if flat.starts_with(b"TFMDK2") => &flat[6..],
            _ => return Err(FormError::form()),
        };
        let mut v = [0u8; TYPED_LEN];
        for (x, c) in v.iter_mut().zip(body.iter()) {
            *x = value_of(*c).ok_or_else(FormError::form)?;
        }
        let r = check_typed(&v);
        let mut data = [0u8; DATA_LEN];
        for (d, x) in data.iter_mut().zip(v.iter()) {
            *d = ALPHABET[*x as usize];
        }
        crypto::wipe(&mut v);
        let s = Secret { data };
        crypto::wipe(&mut data);
        r.map(|_| s)
    })();
    crypto::wipe(&mut flat);
    r
}

/// One group typed at the terminal: upper case, `I` `L` read as 1, `O` as 0, white space and `-` dropped; None when a character is not in
/// the alphabet (`U` too).
pub fn clean_part(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len().min(16));
    for b in text.iter().filter(|b| !b.is_ascii_whitespace() && **b != b'-') {
        match value_of(*b) {
            Some(v) => out.push(ALPHABET[v as usize]),
            None => {
                crypto::wipe(&mut out);
                return None;
            }
        }
    }
    Some(out)
}

/// A group typed at the terminal has the right FORM: five characters of the alphabet (the arithmetic is checked when group 5 is entered).
pub fn group_form_ok(clean: &[u8]) -> bool {
    clean.len() == 5 && clean.iter().all(|c| ALPHABET.contains(c))
}

// ---- the key K, the kit id, the lock ---------------------------------------------------------------------------------------------------

/// The Argon2id parameters of a secret's life: its salt (kept for the secret's life), the passes and the memory in bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Params {
    pub salt: [u8; 16],
    pub ops: u32,
    pub memory: u32,
}

impl Params {
    /// What the writer makes, with a fresh salt.
    pub fn fresh() -> Params {
        let salt: [u8; 16] = crypto::random_bytes(16).try_into().expect("sixteen bytes");
        Params { salt, ops: WRITE_OPS, memory: WRITE_MEMORY }
    }
}

/// K: Argon2id of the 23 characters with the salt, passes and memory.  Err holds the MiB that could not be had.
pub fn derive(secret: &Secret, p: &Params) -> Result<SecretKey, u32> {
    crypto::kit_key(secret.data(), &p.salt, p.ops as u64, p.memory as usize).ok_or(p.memory / 1_048_576)
}

/// The kit id: the first 4 bytes of the keyed hash of a fixed text under K.
pub fn kit_id_bytes(k: &SecretKey) -> [u8; 4] {
    let h = crypto::keyed_hash(k, KIT_ID_LABEL);
    [h[0], h[1], h[2], h[3]]
}

/// The kit id as shown: 8 upper-case hexadecimal characters.
pub fn kit_id_text(k: &SecretKey) -> String {
    crypto::to_hex(&kit_id_bytes(k)).to_ascii_uppercase()
}

/// The lock's AEAD key.
pub fn lock_key(k: &SecretKey) -> SecretKey {
    SecretKey::from_bytes(&crypto::keyed_hash(k, LOCK_KEY_LABEL))
}

/// The master key's id as a person is shown it: `keyfile::fingerprint_text`, upper case.
pub fn id_of(key: &SecretKey) -> String {
    keyfile::fingerprint_text(&keyfile::fingerprint(key)).to_ascii_uppercase()
}

/// Why a lock is not opened.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LockError {
    /// Not a lock this WebMV reads: the field that differs (nothing was derived).
    Field(&'static str),
    /// The secret does not open it (or it was changed).
    Wrong,
}

impl LockError {
    pub fn message(&self) -> String {
        match self {
            LockError::Field(f) => format!("not a recovery lock this WebMV can read ({} differs)", f),
            LockError::Wrong => "the recovery key does not open this lock (another installation's key, or the lock was changed)".to_string(),
        }
    }
}

/// A lock's public header.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LockHeader {
    pub params: Params,
    pub kit_id: [u8; 4],
    pub kit_no: u32,
    pub master_gen: u32,
    pub master_fp: [u8; 16],
    pub nonce: [u8; 24],
}

impl LockHeader {
    /// The kit id as shown (8 upper-case hexadecimal characters).
    pub fn kit_id_text(&self) -> String {
        crypto::to_hex(&self.kit_id).to_ascii_uppercase()
    }
    /// The master key's id as shown (first 4 bytes of the fingerprint, upper case).
    pub fn master_id_text(&self) -> String {
        crypto::to_hex(&self.master_fp[..4]).to_ascii_uppercase()
    }
}

/// Reads and checks the header and the length BEFORE anything is derived.
pub fn read_lock(lock: &[u8]) -> Result<LockHeader, LockError> {
    if lock.len() != LOCK_LEN || &lock[..8] != LOCK_MAGIC {
        return Err(LockError::Field("magic or length"));
    }
    if lock[8] != 1 {
        return Err(LockError::Field("key derivation id"));
    }
    let u = |at: usize| u32::from_be_bytes(lock[at..at + 4].try_into().expect("four bytes"));
    let (ops, memory) = (u(9), u(13));
    if !READ_OPS.contains(&ops) {
        return Err(LockError::Field("ops"));
    }
    if !READ_MEMORY.contains(&memory) || memory % 1_048_576 != 0 {
        return Err(LockError::Field("memory"));
    }
    if lock[61] != 1 {
        return Err(LockError::Field("cipher id"));
    }
    Ok(LockHeader {
        params: Params { salt: lock[17..33].try_into().expect("sixteen bytes"), ops, memory },
        kit_id: lock[33..37].try_into().expect("four bytes"),
        kit_no: u(37),
        master_gen: u(41),
        master_fp: lock[45..61].try_into().expect("sixteen bytes"),
        nonce: lock[62..86].try_into().expect("twenty-four bytes"),
    })
}

/// A lock sealing `master` under K with the given nonce (the known-answer test's form, and what `make_lock` calls).
pub fn make_lock_with(k: &SecretKey, p: &Params, kit_no: u32, master: &SecretKey, master_gen: u32, nonce: &[u8; 24]) -> Vec<u8> {
    let mut lock = Vec::with_capacity(LOCK_LEN);
    lock.extend_from_slice(LOCK_MAGIC);
    lock.push(1);
    lock.extend_from_slice(&p.ops.to_be_bytes());
    lock.extend_from_slice(&p.memory.to_be_bytes());
    lock.extend_from_slice(&p.salt);
    lock.extend_from_slice(&kit_id_bytes(k));
    lock.extend_from_slice(&kit_no.to_be_bytes());
    lock.extend_from_slice(&master_gen.to_be_bytes());
    lock.extend_from_slice(&keyfile::fingerprint(master));
    lock.push(1);
    lock.extend_from_slice(nonce);
    debug_assert_eq!(lock.len(), HEADER_LEN);
    let sealed = crypto::seal_with_nonce(&lock_key(k), nonce, &lock, master.as_bytes());
    lock.extend_from_slice(&sealed);
    lock
}

/// A lock with a fresh nonce.
pub fn make_lock(k: &SecretKey, p: &Params, kit_no: u32, master: &SecretKey, master_gen: u32) -> Vec<u8> {
    let nonce: [u8; 24] = crypto::random_bytes(24).try_into().expect("twenty-four bytes");
    make_lock_with(k, p, kit_no, master, master_gen, &nonce)
}

/// Opens a lock with K: the master key it holds.  The kit id in the header must be K's and the master key's fingerprint must be the header's.
pub fn open_lock(lock: &[u8], k: &SecretKey) -> Result<SecretKey, LockError> {
    let h = read_lock(lock)?;
    if h.kit_id != kit_id_bytes(k) {
        return Err(LockError::Wrong);
    }
    let mut plain = crypto::open_with_nonce(&lock_key(k), &h.nonce, &lock[..HEADER_LEN], &lock[HEADER_LEN..]).map_err(|_| LockError::Wrong)?;
    let master = SecretKey::from_slice(&plain).ok_or(LockError::Wrong);
    crypto::wipe(&mut plain);
    let master = master?;
    if keyfile::fingerprint(&master) != h.master_fp {
        return Err(LockError::Wrong);
    }
    Ok(master)
}

/// The one-time proof `--mark-kept` gives the server: a keyed hash, under K (so under the TYPED secret), of the purpose, the kit's id and a
/// nonce the server just made.  The server holds the stored K and checks it; no secret and no hash that could be tried offline crosses the
/// socket (a fresh nonce makes every proof good once).
pub fn proof(k: &SecretKey, kit_id: &str, nonce: &[u8]) -> [u8; 32] {
    let mut d = PROOF_LABEL.to_vec();
    d.push(0);
    d.extend_from_slice(kit_id.to_ascii_uppercase().as_bytes());
    d.push(0);
    d.extend_from_slice(nonce);
    crypto::keyed_hash(k, &d)
}

// ---- the secret and K kept sealed in the system database (K13) -------------------------------------------------------------------------

// historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
const WRAP_AD: &[u8] = b"tfmd kit wrap v1";

/// The secret's 23 characters and its K sealed under `purpose` (the system database's `kit-wrap` purpose key), bound to the kit id.
pub fn wrap_secret(purpose: &SecretKey, kit_id: &str, secret: &Secret, k: &SecretKey) -> Vec<u8> {
    let mut plain = Vec::with_capacity(DATA_LEN + 32);
    plain.extend_from_slice(secret.data());
    plain.extend_from_slice(k.as_bytes());
    let mut ad = WRAP_AD.to_vec();
    ad.extend_from_slice(kit_id.to_ascii_uppercase().as_bytes());
    let sealed = crypto::seal(purpose, &ad, &plain);
    crypto::wipe(&mut plain);
    sealed
}

/// Reverses `wrap_secret`; None for another key, another kit id or damaged bytes.
pub fn unwrap_secret(purpose: &SecretKey, kit_id: &str, sealed: &[u8]) -> Option<(Secret, SecretKey)> {
    let mut ad = WRAP_AD.to_vec();
    ad.extend_from_slice(kit_id.to_ascii_uppercase().as_bytes());
    let mut plain = crypto::open(purpose, &ad, sealed).ok()?;
    let r = if plain.len() == DATA_LEN + 32 { Secret::from_data(&plain[..DATA_LEN]).zip(SecretKey::from_slice(&plain[DATA_LEN..])) } else { None };
    crypto::wipe(&mut plain);
    r
}

// ---- the lock as a backup's manifest carries it ----------------------------------------------------------------------------------------

/// The `recovery` member of a manifest and the lock a backup carries: the kit id (8 upper-case hexadecimal characters), its number and the lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub kit_id: String,
    pub kit_no: u32,
    pub lock: Vec<u8>,
}

impl Member {
    /// A member for a lock (its header says the rest); None when the lock is not one.
    pub fn of_lock(lock: &[u8]) -> Option<Member> {
        let h = read_lock(lock).ok()?;
        Some(Member { kit_id: h.kit_id_text(), kit_no: h.kit_no, lock: lock.to_vec() })
    }
}

/// What a typed secret opened from a folder of backups: the master key and the secret's own numbers.
pub struct Unlocked {
    pub master: SecretKey,
    pub k: SecretKey,
    pub params: Params,
    pub kit_id: String,
    pub kit_no: u32,
    pub master_gen: u32,
    /// The first lock that opened (the system database's backup when there is one): what `DATA/recovery.lock` becomes.
    pub lock: Vec<u8>,
}

/// Opens the lock of the newest backup of every database in a carried folder (`NAME/STAMP/`) with the typed secret (K15): every lock
/// must open, and to the same master key.  Nothing is written.  `Err` is the sentence to show (a backup with no `recovery` member is named).
pub fn unlock_backups(backups: &std::path::Path, secret: &Secret) -> Result<Unlocked, String> {
    use crate::backup::{list, manifest, names};
    if !backups.is_dir() {
        return Err(format!("{} is not a folder of backups", backups.display()));
    }
    // the newest backup of every database that has a manifest (the abandoned lines and the FAILED- folders are ignored): its lock opens
    let mut dbs = list::databases(backups);
    dbs.sort_by_key(|n| (n != names::SYSTEM, n.clone()));
    let mut locks: Vec<(String, String, Vec<u8>)> = Vec::new();
    for name in dbs {
        let entries = list::of_database(backups, &name, None);
        let Some(newest) = entries.iter().find(|e| matches!(e.state, list::State::Unverified(_)) && e.manifest.data_format != 0 && !e.abandoned) else { continue };
        let text = std::fs::read_to_string(newest.dir.join(crate::backup::MANIFEST_FILE)).map_err(|e| format!("the backup {} of {}: {}", newest.stamp, name, crate::master::reason(&e)))?;
        let read = manifest::parse(&text).map_err(|m| format!("the backup {} of {}: {}", newest.stamp, name, m))?;
        let Some(member) = read.manifest.recovery else {
            return Err(format!("the backup {} of {} carries no recovery lock (it was made before recovery keys opened backups, or by an open backup with no kit): it cannot be unlocked with a recovery key", newest.stamp, name));
        };
        locks.push((name, newest.stamp.clone(), member.lock));
    }
    if locks.is_empty() {
        return Err(format!("{} holds no backup that can be restored (a folder NAME/STAMP/ of verified backups per database)", backups.display()));
    }
    let mut found: Option<Unlocked> = None;
    let mut derived: Vec<(Params, SecretKey)> = Vec::new();
    for (name, stamp, lock) in &locks {
        let h = read_lock(lock).map_err(|e| format!("the backup {} of {}: {}", stamp, name, e.message()))?;
        let k = match derived.iter().find(|(p, _)| *p == h.params) {
            Some((_, k)) => k.clone(),
            None => {
                let k = derive(secret, &h.params).map_err(|mib| format!("the recovery key cannot be derived here: {} MiB of memory are needed and could not be had; stop the wmv service or use a larger machine", mib))?;
                derived.push((h.params, k.clone()));
                k
            }
        };
        let master = open_lock(lock, &k).map_err(|e| match e {
            LockError::Wrong => format!("the recovery key does not open the backup {} of {}: it is another installation's key, or that backup's lock was changed (kit id {})", stamp, name, h.kit_id_text()),
            other => format!("the backup {} of {}: {}", stamp, name, other.message()),
        })?;
        match &found {
            Some(f) if !crypto::ct_eq(f.master.as_bytes(), master.as_bytes()) => {
                return Err(format!("the backups in {} were made under different master keys: the lock of {} ({}) opens another one than the first's; restore each installation on its own", backups.display(), name, stamp));
            }
            Some(_) => {}
            None => found = Some(Unlocked { master, k, params: h.params, kit_id: h.kit_id_text(), kit_no: h.kit_no, master_gen: h.master_gen, lock: lock.clone() }),
        }
    }
    found.ok_or_else(|| "no lock was opened".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use text::json::{self, Json};

    fn kat(name: &str) -> Vec<(String, Json)> {
        let text = include_str!("../../../cleanroom/shared/kat/kat.json");
        let Json::Obj(all) = json::parse(text).expect("kat.json is JSON") else { panic!("kat.json is an object") };
        match all.into_iter().find(|(k, _)| k == name) {
            Some((_, Json::Obj(o))) => o,
            _ => panic!("kat.json has {}", name),
        }
    }

    fn s(o: &[(String, Json)], k: &str) -> String {
        match o.iter().find(|(n, _)| n == k) {
            Some((_, Json::Str(v))) => v.clone(),
            _ => panic!("{} is a string", k),
        }
    }

    fn n(o: &[(String, Json)], k: &str) -> u64 {
        match o.iter().find(|(x, _)| x == k) {
            Some((_, Json::Num(v))) => v.parse().expect("a number"),
            _ => panic!("{} is a number", k),
        }
    }

    fn hex(t: &str) -> Vec<u8> {
        (0..t.len() / 2).map(|i| u8::from_str_radix(&t[i * 2..i * 2 + 2], 16).unwrap()).collect()
    }

    fn kat_secret() -> Secret {
        Secret::from_bytes15(&hex(&s(&kat("recovery_secret"), "secret_hex")))
    }

    #[test]
    fn the_known_secret_is_reproduced_exactly() {
        let k = kat("recovery_secret");
        let secret = kat_secret();
        assert_eq!(std::str::from_utf8(secret.data()).unwrap(), s(&k, "data23"), "115 bits, most significant first, as 23 characters");
        assert_eq!(hex(&s(&k, "canonical_bytes_hex")), secret.data().to_vec());
        let typed = String::from_utf8(secret.typed25().to_vec()).unwrap();
        assert_eq!(typed, s(&k, "typed25"));
        assert_eq!(&typed[23..], s(&k, "check2"));
        let paper = secret.paper();
        assert_eq!(paper.line(), s(&k, "paper_wmv"));
        assert_eq!(paper.line().len(), PRINTED_LEN);
        assert_eq!(n(&k, "paper_wmv_len") as usize, PRINTED_LEN);
        // the kit printed before the rename is still the same secret (its line is `paper`, 37 characters)
        assert_eq!(n(&k, "paper_len") as usize, OLD_PREFIX.len() + 29);
        assert_eq!(s(&k, "paper"), format!("{}{}", OLD_PREFIX, s(&k, "typed29")));
        match k.iter().find(|(x, _)| x == "groups") {
            Some((_, Json::Arr(g))) => {
                for (i, x) in g.iter().enumerate() {
                    let Json::Str(x) = x else { panic!("a string") };
                    assert_eq!(&typed[i * 5..i * 5 + 5], x);
                }
            }
            _ => panic!("groups"),
        }
    }

    #[test]
    fn the_known_secret_decodes_back_and_the_typed_forms_are_accepted() {
        let k = kat("recovery_secret");
        let paper = s(&k, "paper");
        let want = s(&k, "data23");
        let same = |t: &str| decode(t.as_bytes()).map(|x| x.data() == want.as_bytes()).unwrap_or(false);
        assert!(same(&paper), "a kit printed under the old name (TFMD-K2-) is still read");
        let wmv = s(&k, "paper_wmv");
        assert!(same(&wmv) && same(&wmv.to_ascii_lowercase()) && same(&wmv.replace('-', "")) && same(&wmv.replace('-', " ")), "the printed form and its typed shapes");
        assert!(same(&wmv[7..]), "the new prefix is optional too");
        assert!(same(&paper.to_ascii_lowercase()), "case-blind");
        assert!(same(&format!("  {}\n", paper)), "white space and a newline around");
        assert!(same(&paper[8..]), "the prefix is optional");
        assert!(same(&paper.replace('-', " ")), "spaces for hyphens");
        assert!(same(&paper.replace('-', "")), "no separators at all, 31 characters");
        assert!(same(&paper[8..].replace('-', "")), "25 characters");
        // I and L read as 1, O as 0 (the secret has a 0 in its last group: V2NP0)
        assert!(same(&paper.replacen("V2NP0", "V2NPO", 1)));
        assert!(same(&s(&k, "typed29")));
        // U is refused; so is anything else outside the alphabet; so are the wrong lengths
        assert_eq!(decode(paper.replacen("V2NP0", "V2NPU", 1).as_bytes()).err().map(|e| e.reason), Some(Reason::Form));
        assert_eq!(decode(paper.replacen("V2NP0", "V2N!0", 1).as_bytes()).err().map(|e| e.reason), Some(Reason::Form));
        assert_eq!(decode("héllo".as_bytes()).err().map(|e| e.reason), Some(Reason::Form));
        assert_eq!(decode(b"").err().map(|e| e.reason), Some(Reason::Form));
        let bare = paper[8..].replace('-', "");
        assert_eq!(decode(bare[..24].as_bytes()).err().map(|e| e.reason), Some(Reason::Form));
        assert_eq!(decode(format!("{}A", bare).as_bytes()).err().map(|e| e.reason), Some(Reason::Form));
        assert_eq!(decode(format!("XXXXXX{}", bare).as_bytes()).err().map(|e| e.reason), Some(Reason::Form), "31 characters that do not begin TFMDK2");
        assert_eq!(decode(format!("XXXXX{}", bare).as_bytes()).err().map(|e| e.reason), Some(Reason::Form), "30 characters that do not begin WMVK2");
    }

    #[test]
    fn the_located_error_and_the_swap_are_the_known_answers() {
        let k = kat("recovery_secret");
        let loc = match k.iter().find(|(x, _)| x == "located_error") {
            Some((_, Json::Obj(o))) => o.clone(),
            _ => panic!("located_error"),
        };
        let e = decode(s(&loc, "typed25").as_bytes()).err().expect("an error is caught");
        assert_eq!((e.reason, e.group), (Reason::Group, Some(n(&loc, "group") as u8)));
        let e = decode(s(&loc, "paper").as_bytes()).err().unwrap();
        assert_eq!(e.group, Some(3));
        let swap = match k.iter().find(|(x, _)| x == "swap_refused") {
            Some((_, Json::Obj(o))) => o.clone(),
            _ => panic!("swap_refused"),
        };
        let e = decode(s(&swap, "typed25").as_bytes()).err().expect("a swap is refused");
        assert_eq!((e.reason, e.group), (Reason::Checksum, None));
    }

    #[test]
    fn every_substitution_is_named_at_its_group_and_every_swap_is_refused() {
        let secret = Secret::generate();
        let t = secret.typed25();
        let want = std::str::from_utf8(&t).unwrap().to_string();
        assert!(decode(want.as_bytes()).is_ok());
        for p in 0..TYPED_LEN {
            for c in ALPHABET.iter().filter(|c| **c != t[p]) {
                let mut m = t;
                m[p] = *c;
                let e = decode(&m).err().expect("a substitution is caught");
                assert_eq!((e.reason, e.group), (Reason::Group, Some((p / 5 + 1) as u8)), "position {} -> {}", p, *c as char);
            }
        }
        for i in 0..TYPED_LEN {
            for j in i + 1..TYPED_LEN {
                if t[i] == t[j] {
                    continue;
                }
                let mut m = t;
                m.swap(i, j);
                let e = decode(&m).err().expect("a swap is refused");
                assert_eq!(e.reason, Reason::Checksum, "swap {} {}", i, j);
            }
        }
    }

    #[test]
    fn any_secret_round_trips_and_the_line_is_the_frozen_shape() {
        for _ in 0..50 {
            let secret = Secret::generate();
            let p = secret.paper();
            let line = p.line();
            assert_eq!(line.len(), PRINTED_LEN);
            assert!(line.starts_with(PREFIX));
            assert!(line[7..].bytes().all(|b| b == b'-' || ALPHABET.contains(&b)));
            assert!(!line.contains(['I', 'L', 'O', 'U']) || line.starts_with("WMV"), "no I, L, O or U in the characters");
            assert!(!line[7..].contains(['I', 'L', 'O', 'U']));
            assert_eq!(line[7..].split('-').count(), 5);
            let back = decode(line.as_bytes()).map_err(|e| e.message()).unwrap();
            assert_eq!(back.data(), secret.data());
            // 115 bits: the top five bits of the last symbol are all that is there (no symbol is wider than 5 bits)
            assert!(secret.data().iter().all(|c| ALPHABET.contains(c)));
        }
    }

    #[test]
    fn a_part_typed_at_the_terminal_is_cleaned_and_its_form_checked() {
        assert_eq!(clean_part(b" 24q4p ").unwrap(), b"24Q4P");
        assert_eq!(clean_part(b"2i4o-p").unwrap(), b"2140P".to_vec());
        assert!(clean_part(b"24U4P").is_none() && clean_part(b"24*4P").is_none());
        assert!(group_form_ok(b"24Q4P") && !group_form_ok(b"24Q4") && !group_form_ok(b"24Q4PT") && !group_form_ok(b"24U4P"));
    }

    #[test]
    fn an_error_message_holds_no_input() {
        let k = kat("recovery_secret");
        let loc = match k.iter().find(|(x, _)| x == "located_error") {
            Some((_, Json::Obj(o))) => o.clone(),
            _ => panic!("located_error"),
        };
        let e = decode(s(&loc, "paper").as_bytes()).err().unwrap();
        let m = e.message();
        assert!(m.contains("group 3 of 5") && m.contains("recovery key"));
        assert!(!m.contains("ZXZY8") && !m.contains("TFMD-K2-"), "{}", m);
        for r in [FormError::form(), FormError::checksum(), FormError { reason: Reason::OtherKey, group: None }] {
            assert!(r.message().contains("recovery key"));
        }
    }

    fn lock_kat() -> Vec<(String, Json)> {
        kat("recovery_lock")
    }

    fn params_of(l: &[(String, Json)]) -> Params {
        Params { salt: hex(&s(l, "salt_hex")).try_into().unwrap(), ops: n(l, "ops") as u32, memory: n(l, "memory_bytes") as u32 }
    }

    #[test]
    fn the_known_lock_is_reproduced_byte_for_byte_and_opens() {
        let l = lock_kat();
        let secret = kat_secret();
        assert_eq!(secret.data().to_vec(), hex(&s(&l, "password_hex")));
        let p = params_of(&l);
        let kk = derive(&secret, &p).expect("64 MiB");
        assert_eq!(crypto::to_hex(kk.as_bytes()), s(&l, "kdf_output_K_hex"), "Argon2id agrees with openssl kdf");
        assert_eq!(kit_id_text(&kk), s(&l, "kit_id"));
        assert_eq!(crypto::to_hex(&kit_id_bytes(&kk)), s(&l, "kit_id_hex_lower"));
        assert_eq!(crypto::to_hex(lock_key(&kk).as_bytes()), s(&l, "aead_key_hex"));
        let master = SecretKey::from_slice(&hex(&s(&l, "master_hex"))).unwrap();
        assert_eq!(crypto::to_hex(&keyfile::fingerprint(&master)), s(&l, "master_fingerprint_hex"));
        let nonce: [u8; 24] = hex(&s(&l, "nonce_hex")).try_into().unwrap();
        let lock = make_lock_with(&kk, &p, n(&l, "kit_no") as u32, &master, n(&l, "master_gen") as u32, &nonce);
        assert_eq!(lock.len(), LOCK_LEN);
        assert_eq!(crypto::to_hex(&lock[..HEADER_LEN]), s(&l, "header_hex"));
        assert_eq!(crypto::to_hex(&lock), s(&l, "lock_hex"));
        assert_eq!(text::encode::base64url_encode(&lock), s(&l, "lock_b64url"));
        let back = open_lock(&hex(&s(&l, "lock_hex")), &kk).expect("the known lock opens");
        assert_eq!(back.as_bytes(), master.as_bytes());
        let h = read_lock(&lock).unwrap();
        assert_eq!((h.kit_id_text(), h.kit_no, h.master_gen, h.master_id_text()), (s(&l, "kit_id"), 1, 1, "880316D0".to_string()));
    }

    #[test]
    fn the_lock_re_sealed_to_the_next_master_by_a_routine_rotation_is_the_known_answer() {
        // K19: the SAME secret, salt and K; only the master (m2, generation 2), the fingerprint field and the nonce change
        let r = kat("recovery_lock_rotated");
        let base = lock_kat();
        assert_eq!(s(&r, "secret_data23").as_bytes(), kat_secret().data().as_slice());
        let kk = derive(&kat_secret(), &params_of(&[("salt_hex".to_string(), Json::Str(s(&r, "salt_hex"))), ("ops".to_string(), Json::Num("3".into())), ("memory_bytes".to_string(), Json::Num("67108864".into()))])).expect("64 MiB");
        assert_eq!(crypto::to_hex(kk.as_bytes()), s(&base, "kdf_output_K_hex"), "the K is the one the first lock has");
        assert_eq!(crypto::to_hex(lock_key(&kk).as_bytes()), s(&r, "aead_key_hex"));
        let m2 = SecretKey::from_slice(&hex(&s(&r, "master_hex"))).unwrap();
        assert_eq!(crypto::to_hex(&keyfile::fingerprint(&m2)), s(&r, "master_fingerprint_hex"));
        let p = Params { salt: hex(&s(&r, "salt_hex")).try_into().unwrap(), ops: 3, memory: 67_108_864 };
        let nonce: [u8; 24] = hex(&s(&r, "nonce_hex")).try_into().unwrap();
        let lock = make_lock_with(&kk, &p, n(&r, "kit_no") as u32, &m2, n(&r, "master_gen") as u32, &nonce);
        assert_eq!(crypto::to_hex(&lock[..HEADER_LEN]), s(&r, "header_hex"));
        assert_eq!(crypto::to_hex(&lock), s(&r, "lock_hex"));
        assert_eq!(text::encode::base64url_encode(&lock), s(&r, "lock_b64url"));
        assert_eq!(open_lock(&lock, &kk).unwrap().as_bytes(), m2.as_bytes());
        let h = read_lock(&lock).unwrap();
        assert_eq!((h.kit_id_text(), h.kit_no, h.master_gen), (s(&r, "kit_id"), 1, 2));
    }

    #[test]
    fn a_changed_lock_byte_and_a_wrong_key_are_refused_and_the_header_is_read_before_deriving() {
        let l = lock_kat();
        let kk = derive(&kat_secret(), &params_of(&l)).unwrap();
        let lock = hex(&s(&l, "lock_hex"));
        for i in 0..LOCK_LEN {
            let mut m = lock.clone();
            m[i] ^= 1;
            assert!(open_lock(&m, &kk).is_err(), "a flipped bit of byte {} must not open", i);
        }
        assert!(open_lock(&lock, &SecretKey::generate()).is_err());
        assert!(open_lock(&lock[..LOCK_LEN - 1], &kk).is_err());
        // ops and memory outside what a reader accepts are refused with no derivation
        let mut m = lock.clone();
        m[9..13].copy_from_slice(&2u32.to_be_bytes());
        assert_eq!(read_lock(&m), Err(LockError::Field("ops")));
        m[9..13].copy_from_slice(&11u32.to_be_bytes());
        assert_eq!(read_lock(&m), Err(LockError::Field("ops")));
        let mut m = lock.clone();
        m[13..17].copy_from_slice(&(67_108_864u32 - 1_048_576).to_be_bytes());
        assert_eq!(read_lock(&m), Err(LockError::Field("memory")));
        m[13..17].copy_from_slice(&(1_073_741_824u32 + 1_048_576).to_be_bytes());
        assert_eq!(read_lock(&m), Err(LockError::Field("memory")));
        m[13..17].copy_from_slice(&(67_108_864u32 + 1).to_be_bytes());
        assert_eq!(read_lock(&m), Err(LockError::Field("memory")));
        let mut m = lock.clone();
        m[8] = 2;
        assert_eq!(read_lock(&m), Err(LockError::Field("key derivation id")));
        let mut m = lock.clone();
        m[61] = 2;
        assert_eq!(read_lock(&m), Err(LockError::Field("cipher id")));
        // the largest and smallest numbers a reader takes
        let mut m = lock.clone();
        m[9..13].copy_from_slice(&10u32.to_be_bytes());
        m[13..17].copy_from_slice(&1_073_741_824u32.to_be_bytes());
        assert!(read_lock(&m).is_ok());
    }

    #[test]
    fn a_lock_made_here_opens_and_the_proof_depends_on_k_the_id_and_the_nonce() {
        let master = SecretKey::generate();
        let kk = SecretKey::generate();
        let p = Params { salt: [7; 16], ops: 3, memory: WRITE_MEMORY };
        let lock = make_lock(&kk, &p, 2, &master, 1);
        assert_eq!(open_lock(&lock, &kk).unwrap().as_bytes(), master.as_bytes());
        assert_ne!(make_lock(&kk, &p, 2, &master, 1), lock, "a fresh nonce every time");
        assert_eq!(Member::of_lock(&lock).map(|m| (m.kit_id, m.kit_no)), Some((kit_id_text(&kk), 2)));
        let a = proof(&kk, "8FA4A992", &[1u8; 32]);
        assert_ne!(a, proof(&kk, "8FA4A992", &[2u8; 32]));
        assert_ne!(a, proof(&kk, "8FA4A993", &[1u8; 32]));
        assert_ne!(a, proof(&SecretKey::generate(), "8FA4A992", &[1u8; 32]));
        assert_eq!(a, proof(&kk, "8fa4a992", &[1u8; 32]), "the id is case-blind");
    }
}
