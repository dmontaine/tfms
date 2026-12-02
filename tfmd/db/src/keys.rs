// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The keys of a database (storage format 2, `cleanroom/shared/storage-step.md` section 5; format 3,
//! `key-rotation-design.md` section 2).
//!
//! Every field key and purpose key derives from the database's FIELD ROOT - stored in the key file (version 2;
//! generation 1 of a moved database is the root every earlier build derived from the master key, `field_root`,
//! which only the move computes) - and from ids that are random and never reused, so no name and no number that
//! can change or be reused is in a key.
//!
//! * the database's `db_id` (32 hex digits, random at creation, recorded in the key file, the write-once record
//!   of the `DB_ID` keyspace and the header of every archive file; never derived again);
//! * a file's id (`file/1.id`, 32 hex digits, random at creation);
//! * a field key: `keyed_hash(root, "tfmd field key v2\0" + db_id + "\0" + file id + "\0" + fid)`,
//!   where `fid` is the field's key id (`FileRow::key_fid`);
//! * a purpose key: `keyed_hash(root, "tfmd purpose key v1\0" + db_id + "\0" + label)` with a label
//!   from the fixed table `PURPOSE_LABELS`.
//!
//! The keys of storage format 1 (derived from the database's NAME, the file's keyspace number and
//! the field's position) survive only as `field_key_v1`, which the move and the read-only opener
//! of the audit's old bodies (`MoveRecord`) use.

use crypto::SecretKey;
use std::sync::Arc;

/// The root every field key of the installation derives from (from the master key).
pub fn field_root(master: &SecretKey) -> SecretKey {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    SecretKey::from_bytes(&crypto::keyed_hash(master, b"tfmd field key root v1"))
}

/// A format-1 field key: derived from the database's name, the file's keyspace number and the
/// field's position.  Read-only use: the move opens the values it re-seals, and the audit's old
/// bodies are opened, with it.
pub fn field_key_v1(root: &SecretKey, db_name: &str, file_ks: u32, field: u32) -> SecretKey {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    let label = format!("tfmd field key v1\0{}\0{}\0{}", db_name, file_ks, field);
    SecretKey::from_bytes(&crypto::keyed_hash(root, label.as_bytes()))
}

/// The key of one encrypted field (format 2): from the database's id, the file's id and the
/// field's key id.
pub fn field_key_v2(root: &SecretKey, db_id: &str, file_id: &str, fid: u32) -> SecretKey {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    let label = format!("tfmd field key v2\0{}\0{}\0{}", db_id, file_id, fid);
    SecretKey::from_bytes(&crypto::keyed_hash(root, label.as_bytes()))
}

/// The purposes a database has a key for.  The table is fixed: a key for another label is a bug.
pub const PURPOSE_LABELS: &[&str] = &["apps-etag", "bulk-plan", "kit-wrap", "approvals-mac"];

/// The key of a purpose of the database (`label` is one of `PURPOSE_LABELS`).
///
/// Panics for a label that is not in the table: a purpose is added to the table, in code.
pub fn purpose_key(root: &SecretKey, db_id: &str, label: &str) -> SecretKey {
    assert!(PURPOSE_LABELS.contains(&label), "{:?} is not a purpose key label (db::keys::PURPOSE_LABELS)", label);
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    let data = format!("tfmd purpose key v1\0{}\0{}", db_id, label);
    SecretKey::from_bytes(&crypto::keyed_hash(root, data.as_bytes()))
}

/// The id every database of storage format 1 or 2 was given, made from its own key (random, 256 bits, one per
/// database): 128 bits as 32 hex digits.  **A database's id is a recorded fact now** (key file version 2, the data
/// file, the header of every archive file) and is never derived again: this is reachable only by the move, which
/// writes the id it gives a format-1 database, and for a format-2 data file that has no record of its id.
pub(crate) fn db_id_of(db_key: &SecretKey) -> String {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    crypto::to_hex(&crypto::keyed_hash(db_key, b"tfmd database id v1")[..16])
}

/// A new random id: 128 random bits as 32 hex digits.
pub fn new_db_id() -> String {
    crypto::to_hex(&crypto::random_bytes(16))
}

/// True for a database id or a file id: 32 lower-case hex digits.
pub fn is_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The field roots a database may use: the one in use (it seals, and every purpose key derives from it) and the older ones kept for READING
/// (an audit body written under one; a value still waiting for its re-seal in phase 2 of a rotation).
struct Roots {
    current: (u32, SecretKey),
    kept: Vec<(u32, SecretKey)>,
    /// Phase 2 of a rotation is running: the live read path may open values of the kept generations.  Once the database is `done` it may not
    /// (key-rotation-names.md section 15 item 1).
    accept_kept: bool,
}

/// What a process that holds the master key can derive for one open database.  Clones share the roots, so a change of what the live path
/// may read (`set_accept_kept`) is seen by every handle.
#[derive(Clone)]
pub struct Crypt {
    roots: Arc<std::sync::RwLock<Roots>>,
    db_id: Arc<str>,
    /// The database's NAME: what a keyed value is bound to besides its `db_id`, so a value made for one database is
    /// refused by another even when a copy of it shares the id (backup design 8a S1).
    name: Arc<str>,
}

impl Crypt {
    pub fn new(root: SecretKey, db_id: &str) -> Crypt {
        Crypt::named(root, db_id, "")
    }

    pub fn named(root: SecretKey, db_id: &str, name: &str) -> Crypt {
        Crypt::with_roots(1, root, Vec::new(), false, db_id, name)
    }

    /// A database whose field root is generation `gen` (and which keeps the older roots `kept`, ascending, for reading).
    pub fn with_roots(gen: u32, root: SecretKey, kept: Vec<(u32, SecretKey)>, accept_kept: bool, db_id: &str, name: &str) -> Crypt {
        Crypt { roots: Arc::new(std::sync::RwLock::new(Roots { current: (gen, root), kept, accept_kept })), db_id: Arc::from(db_id), name: Arc::from(name) }
    }

    fn roots(&self) -> std::sync::RwLockReadGuard<'_, Roots> {
        self.roots.read().unwrap_or_else(|e| e.into_inner())
    }

    /// The key of a purpose that is BOUND TO THE DATABASE'S NAME as well as its id: every keyed value the server hands
    /// out (a record's ETag, an app's ETag, a bulk plan's approval, a held result, a cursor) is made with this, so a
    /// value made for one database is refused by another.  Never used to seal anything that is stored.  Always derived from the
    /// CURRENT root: nothing made under an older root is verified after the switch (section 15 D3).
    pub fn bound_key(&self, label: &str) -> SecretKey {
        let base = purpose_key(&self.roots().current.1, &self.db_id, label);
        // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
        SecretKey::from_bytes(&crypto::keyed_hash(&base, format!("tfmd name-bound key v1\0{}", self.name).as_bytes()))
    }

    pub fn db_id(&self) -> &str {
        &self.db_id
    }

    /// The root the keys derive from (the move opens format-1 values with it): the one in use.
    pub fn root(&self) -> SecretKey {
        self.roots().current.1.clone()
    }

    /// The generation of the root in use.
    pub fn root_gen(&self) -> u32 {
        self.roots().current.0
    }

    /// The key of the field whose key id is `fid` in the file whose id is `file_id`, under the root in use.
    pub fn field_key(&self, file_id: &str, fid: u32) -> SecretKey {
        field_key_v2(&self.roots().current.1, &self.db_id, file_id, fid)
    }

    /// The keys of one field across generations: the one in use, and the kept ones (readable only while `accept_kept`).
    pub fn field_ring(&self, file_id: &str, fid: u32) -> record::enc::FieldRing {
        let r = self.roots();
        record::enc::FieldRing {
            current: (r.current.0, field_key_v2(&r.current.1, &self.db_id, file_id, fid)),
            kept: r.kept.iter().map(|(g, k)| (*g, field_key_v2(k, &self.db_id, file_id, fid))).collect(),
            accept_kept: r.accept_kept,
        }
    }

    /// The stored form of `plain` for the field `fid` of the file `file_id`, record `record_id`, sealed under the root in use (`e2` at
    /// generation 1, `e3:G:` after a rekey).
    pub fn seal_field_value(&self, file_id: &str, fid: u32, record_id: &[u8], plain: &[u8]) -> Vec<u8> {
        record::enc::seal_value(&self.field_ring(file_id, fid), record::enc::Bound { file_id, fid }, record_id, plain)
    }

    /// The key of the field under the root of generation `gen`, whether it is the one in use or a kept one (the re-seal and the audit's
    /// old bodies read through it; the live read path does not).
    pub fn field_key_of_gen(&self, gen: u32, file_id: &str, fid: u32) -> Option<SecretKey> {
        let r = self.roots();
        if r.current.0 == gen {
            return Some(field_key_v2(&r.current.1, &self.db_id, file_id, fid));
        }
        r.kept.iter().find(|(g, _)| *g == gen).map(|(_, k)| field_key_v2(k, &self.db_id, file_id, fid))
    }

    /// True when the live read path holds a key for generation `gen`: the one in use, or a kept one while `accept_kept`.  A value of any
    /// other generation is retired (`key.generation_retired`).
    pub fn reads_generation(&self, gen: u32) -> bool {
        let r = self.roots();
        r.current.0 == gen || (r.accept_kept && r.kept.iter().any(|(g, _)| *g == gen))
    }

    /// Whether the live read path may open values of the kept generations (true only in phase 2 of a rotation).
    pub fn set_accept_kept(&self, on: bool) {
        self.roots.write().unwrap_or_else(|e| e.into_inner()).accept_kept = on;
    }

    pub fn accept_kept(&self) -> bool {
        self.roots().accept_kept
    }

    /// The key of a purpose (one of `PURPOSE_LABELS`), under the root in use.
    pub fn purpose_key(&self, label: &str) -> SecretKey {
        purpose_key(&self.roots().current.1, &self.db_id, label)
    }
}

impl std::fmt::Debug for Crypt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Crypt({})", self.db_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_depend_on_every_id_and_on_nothing_else() {
        let root = field_root(&SecretKey::from_bytes(&[3; 32]));
        let (d1, d2) = ("a".repeat(32), "b".repeat(32));
        let (f1, f2) = ("1".repeat(32), "2".repeat(32));
        let k = field_key_v2(&root, &d1, &f1, 7);
        assert_eq!(k.as_bytes(), field_key_v2(&root, &d1, &f1, 7).as_bytes(), "derived, so equal every time");
        for other in [field_key_v2(&root, &d2, &f1, 7), field_key_v2(&root, &d1, &f2, 7), field_key_v2(&root, &d1, &f1, 8)] {
            assert_ne!(k.as_bytes(), other.as_bytes());
        }
        assert_ne!(k.as_bytes(), field_key_v1(&root, "main", 16, 7).as_bytes());
        // purposes are apart from each other, from the databases and from field keys
        let (a, b) = (purpose_key(&root, &d1, "apps-etag"), purpose_key(&root, &d1, "bulk-plan"));
        assert_ne!(a.as_bytes(), b.as_bytes());
        assert_ne!(a.as_bytes(), purpose_key(&root, &d2, "apps-etag").as_bytes());
        assert_ne!(a.as_bytes(), k.as_bytes());
        assert!(is_id(&new_db_id()) && new_db_id() != new_db_id());
    }

    #[test]
    fn a_keyed_value_is_bound_to_the_databases_name_as_well_as_its_id() {
        // a copy of a database keeps its origin's id (backup design 8a S1): what is handed out under one name is not
        // valid under the other
        let root = field_root(&SecretKey::from_bytes(&[3; 32]));
        let id = new_db_id();
        let (a, b) = (Crypt::named(root.clone(), &id, "orders"), Crypt::named(root.clone(), &id, "orders-copy"));
        assert_eq!(a.purpose_key("apps-etag").as_bytes(), b.purpose_key("apps-etag").as_bytes(), "the stored seal key is not changed by the name");
        for label in PURPOSE_LABELS {
            assert_ne!(a.bound_key(label).as_bytes(), b.bound_key(label).as_bytes());
            assert_ne!(a.bound_key(label).as_bytes(), a.purpose_key(label).as_bytes());
            assert_eq!(a.bound_key(label).as_bytes(), Crypt::named(root.clone(), &id, "orders").bound_key(label).as_bytes());
        }
    }

    #[test]
    #[should_panic(expected = "not a purpose key label")]
    fn a_label_outside_the_table_is_refused() {
        let root = field_root(&SecretKey::from_bytes(&[3; 32]));
        let _ = purpose_key(&root, &new_db_id(), "anything");
    }
}
