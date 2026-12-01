// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The layout the move gives a database (stage S2 of `cleanroom/shared/storage-step-plan.md`):
//! the fixed keyspaces in ONE numbering with one record kind each (`store::ks`), and `file/1`
//! records in place of the catalog rows and definitions.
//!
//! `Layout::read` reads the format-1 file (read-only) and works out everything the move does that
//! is not a row-for-row copy: which file gets which keyspace, each file's `file/1` record, the
//! aliases that are dropped (with every place that names them), the saved lists whose names are
//! renamed, the counters, and what cannot be carried and is kept in `QUARANTINE`.  `route` then
//! says where one row of the old file goes.  Both the build and the verification make their own
//! `Layout` from the old file, so the verification does not trust the build's.
//!
//! What goes where (format-1 keyspace, then its rows):
//!
//! | format 1 | format 2 |
//! |---|---|
//! | 1 CATALOG, 5 DEFS | `FILES` (2 rows become 1 `file/1` record; orphans are quarantined) |
//! | 2 SEQUENCES | `SEQUENCES` (the counter of `id:K` follows its file; an SD next id is merged in) |
//! | 3 USERS | `USERS` (the lock-out, `locked_until`, is taken off the record into `SIGNIN_STATE`) |
//! | 4 SETTINGS | `SYS_SETTINGS`, `DB_SETTINGS`, `CATALOG_STATE`, `JOURNAL_STATE`, `SIGNIN_STATE`, `ELEVATE_STATE`, `TOTP_STEPS` (each old key to its record; `settings::legacy` says which), `SETTINGS_HOLDING` (the switches of the databases, held by the system database until each has moved), `QUARANTINE` (a key nothing reads) |
//! | 6 LISTS (`h NUL owner NUL name`, `c NUL owner NUL name NUL n`) | `LIST_HEADERS`, `LIST_CHUNKS` (a dot in a name becomes `_`) |
//! | 7 PROGRAMS (by the start of the key) | `PROGRAMS`, `PROJECT_FILES`, `DEPLOYMENT`, `DEPLOY_VERSIONS`, `DEPLOY_FROZEN`, `TRUST`, `JOBS`, `JOB_POLICIES`, `JOB_RUNS`, `APP_AUDIENCES`, `APP_VIEWS`, `BULK_UNDO_META` (expired), `BULK_PLANS_USED`; the app key, the sealed undo rows and the pending plans' rows go to `QUARANTINE` |
//! | 16 and up: a file's records, its indexes | 32 and up (every file number moves up by 16); the index keyspace is rebuilt from the new number and the field id |
//! | system database 18, 19, 20 | `TOKENS`, `ACTION_CONFIRMATIONS`, `AI_PROVIDERS` / `AI_STANDING` / `AI_USAGE`; the helper's limits go to `SYS_SETTINGS`, its record of each database is held for that database |
//!
//! Anything else - a row whose key is not of the kind of the keyspace it would go to, a keyspace
//! that holds no catalogued file - is kept whole in `QUARANTINE`, never dropped and never guessed.

use crate::dates::{self, nfc_id, EncField, MoveKeys, TemporalField};
use crate::moverec::{MoveRecord, MovedField, MovedFileRec};
use crate::migrate::for_each_row;
use crate::Result;
use catalog::filerec;
use catalog::jx;
use catalog::legacy::{self, LegacyAlias};
use catalog::model::{Computed, FieldDef, FileDef, GroupDef};
use catalog::{FieldType, FileMeta, FileRow, State};
use settings::legacy::{self as legacy_settings, AiKey, Key as SettingKey};
use settings::state::{CatalogState, Lock, LockKind};
use settings::{Overrides, Scope};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;
use store::{ks, Keyspace, RawFile, RawRow};
use text::json::Json;

/// Keyspaces of storage format 1 that are not a file's.
const V1_SEQUENCES: Keyspace = 2;
const V1_USERS: Keyspace = 3;
const V1_SETTINGS: Keyspace = 4;
const V1_LISTS: Keyspace = 6;
const V1_PROGRAMS: Keyspace = 7;
/// The system database's keyspaces above the first user one.
const V1_TOKENS: Keyspace = 18;
const V1_APPROVALS: Keyspace = 19;
const V1_AI: Keyspace = 20;
/// Every file number moves up by this much (the fixed keyspaces now fill 1 to 31).
const SHIFT: Keyspace = ks::FIRST_USER - legacy::V1_FIRST_USER;
/// The largest field id format 1 kept apart in an index keyspace.
const V1_MAX_INDEXED_FIELD_ID: u32 = 0x7FF;
/// The most referrers listed for one alias.
const MAX_REFERRERS: usize = 200;

/// An alias the move does not carry, and every place that names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedAlias {
    pub file: String,
    /// The field it was an alias of.
    pub field: String,
    pub alias: String,
    pub heading: Option<String>,
    pub width: Option<u32>,
    pub pattern: Option<String>,
    /// Computed fields and column lists of the file, deployed programs and project files, jobs and
    /// saved views that name both the file and the alias (a word of the same spelling: a person
    /// reads each to see whether it meant the alias).
    pub referrers: Vec<String>,
}

/// A catalog name that held a dot (the dot means "a member of": a name holds none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamedName {
    /// `file`, `field`, `reverse name` or `group`.
    pub kind: &'static str,
    /// The file it belongs to (its new name; for a file, itself).
    pub file: String,
    pub old: String,
    pub new: String,
    /// Words (lower case) that a text must all hold as whole words to be said to name it.
    needs: Vec<String>,
    /// What was rewritten inside the catalog, and the places outside it that name the old name.
    pub referrers: Vec<String>,
}

/// A name with its dots written `_`.
fn undot(s: &str) -> String {
    s.replace('.', "_")
}

/// `text` with each whole-word occurrence of `old` (any case) written `new`.
fn replace_word(text: &str, old: &str, new: &str) -> String {
    let (lower, w) = (text.to_lowercase(), old.to_lowercase());
    if w.is_empty() || lower.len() != text.len() {
        return text.to_string();
    }
    let mut out = String::new();
    let mut from = 0;
    while let Some(i) = lower[from..].find(&w) {
        let at = from + i;
        let end = at + w.len();
        let before = text[..at].chars().next_back();
        let after = text[end..].chars().next();
        out.push_str(&text[from..at]);
        if !before.is_some_and(word_char) && !after.is_some_and(word_char) {
            out.push_str(new);
        } else {
            out.push_str(&text[at..end]);
        }
        from = end;
    }
    out.push_str(&text[from..]);
    out
}

/// A saved select list whose name held a dot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamedList {
    pub owner: String,
    pub old: String,
    pub new: String,
}

/// What an SD import left in a file's catalog row that format 2 does not keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdLeftover {
    pub file: String,
    pub records_written: String,
    pub next_seq: String,
    pub flags: String,
    pub trigger: String,
}

/// One file of the old catalog and what it becomes.
#[derive(Debug, Clone)]
pub struct MovedFile {
    pub name: String,
    pub old_ks: Keyspace,
    pub new_ks: Keyspace,
    /// The row as format 2 holds it (new keyspace; `key_ks` is the old one).
    pub row: FileRow,
    /// The description with the aliases removed and one stored field to a position; None when the
    /// file had none.
    pub def: Option<FileDef>,
    /// The description as format 1 held it, aliases apart (for the refusing conditions).
    pub old_def: Option<FileDef>,
    pub aliases: Vec<DroppedAlias>,
    pub sd: Option<SdLeftover>,
    /// What was changed to make the description fit format 2: a stored field that shared a
    /// position with another became a computed field over it; an index no field declared.
    pub notes: Vec<String>,
    /// The date, time and datetime fields whose stored values the move rewrites to the digits of
    /// format 2 (`dates`).
    pub temporal: Vec<TemporalField>,
    /// The indexes the move makes again from the rewritten records: those on a temporal field, and
    /// on a stored computed field of a file whose temporal values change.
    pub rebuild: Vec<u32>,
    /// The stored computed fields of the file are computed again from the rewritten values.
    pub recompute: bool,
    /// The encrypted positions of the file: each is opened (format-1 value, or a value found in the
    /// clear) and sealed in format 2.
    pub enc: Vec<EncField>,
    /// The ids of the ref fields that match the target's id (no `key`): their values are written in
    /// NFC, as the records they name now are, and their indexes are made again.
    pub id_refs: Vec<u32>,
}

/// An ISO date, time or datetime literal found in a place a person wrote it: a deployed program, a
/// form, an app, a saved query, a job, a saved view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsoUse {
    /// What holds it, in words.
    pub place: String,
    pub literals: Vec<String>,
}

/// Where one row of the old file goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Routed {
    Put(RawRow),
    /// Kept whole in `QUARANTINE`: the row that is written there.
    Quarantine(RawRow),
    /// Merged into something else (the catalog rows and definitions into `file/1` records, the
    /// counters of files into the synthetic rows).  The old index rows of a field whose values the
    /// move rewrote are consumed too: their replacements come with the record (`Many`).
    Consumed,
    /// A record with its values rewritten, and the index rows made again for it.
    Many(Vec<RawRow>),
    /// A record the move cannot carry (an encrypted value that does not open): the whole move is refused,
    /// nothing is carried unchanged and nothing is quarantined.
    Refused(String),
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub system: bool,
    pub files: Vec<MovedFile>,
    by_old: BTreeMap<Keyspace, usize>,
    /// Rows of the fixed keyspaces of format 1, by (old keyspace, new keyspace).
    pub moved: BTreeMap<(Keyspace, Keyspace), u64>,
    pub renamed_lists: Vec<RenamedList>,
    /// Catalog names that held a dot and are written with `_` (files, fields, reverse names,
    /// groups), each with the places outside the catalog that name it.
    pub renamed_names: Vec<RenamedName>,
    /// Programs deployed under a name with a dot: they are NOT renamed (their sources and callers
    /// need `tfmd basic convert`); each is listed.
    pub dotted_programs: Vec<String>,
    /// What the move rewrote inside the catalog for a renamed name (a computed expression, a
    /// column list).
    pub rewritten: Vec<String>,
    /// Old file name -> new file name, for the files that were renamed.
    file_map: BTreeMap<String, String>,
    /// What the old catalog held that is no file's: rows that are not catalog rows, definitions
    /// of no file.  Each is a row of `QUARANTINE`.
    pub orphans: Vec<RawRow>,
    /// The final counter of each file's sequential ids, by old keyspace.
    counters: BTreeMap<Keyspace, u64>,
    pub refusals: Vec<String>,
    /// The keys the move opens and seals encrypted dates with.
    pub keys: MoveKeys,
    /// The catalog as the new file will hold it, for computing stored computed fields again.
    state: Option<Arc<State>>,
    /// Where the ISO literals of deployed source, forms, queries, jobs and saved views are.
    pub iso_uses: Vec<IsoUse>,
    /// What the move expires: the undo records of bulk updates and the rows of pending bulk plans,
    /// sealed under format-1 keys and made against the stored bytes of format 1 (each is listed, and
    /// each row is kept whole in `QUARANTINE`).
    pub expired_bulk: Vec<String>,
    /// The number of entries the audit journal held when it was read: the format-1 entries.
    pub audit_entries: u64,
    /// Per file: the positions that hold data and no field (taken as dropped: never given again).
    pub dropped_found: Vec<(String, Vec<u32>)>,
    /// What the move makes of the settings and the state of the old file (stage S5).
    pub settings: SettingsMove,
}

/// What the move makes of the settings and the security state of the old file (stage S5): the old
/// rows are read, once, into the records of format 2 - the settings records, the catalog's and the
/// journal's state, the sign-in, elevation and second-factor state - and `route` consumes them; a
/// row no part of tfmd reads is kept whole in `QUARANTINE`.  The system database holds the old
/// switches of every database in `SETTINGS_HOLDING` until that database has moved and pulled its
/// own (`Options::held`).
#[derive(Debug, Clone, Default)]
pub struct SettingsMove {
    /// The old rows read into the records below.
    handled: HashSet<(Keyspace, Vec<u8>)>,
    /// Why an old row is kept in `QUARANTINE` (a row of a known kind that does not read).
    why: BTreeMap<(Keyspace, Vec<u8>), String>,
    /// The rows no row of the old file gives: the records themselves.
    rows: Vec<RawRow>,
    /// What the system database holds for each database (system database only).
    pub held: BTreeMap<String, Vec<(String, String)>>,
    /// What the dry run and the report say of it.
    pub lines: Vec<String>,
}

/// `name = value, name = value` of the overrides.
fn describe_overrides(o: &Overrides) -> String {
    o.iter().map(|(k, v)| format!("{} = {}", k, v.to_text())).collect::<Vec<_>>().join(", ")
}

/// A user record of format 1 without its `locked_until`: format 2 keeps the lock-out in
/// `SIGNIN_STATE`, off the user's record.  A record that is not a JSON object is left as it is.
fn strip_locked_until(v: &[u8]) -> Vec<u8> {
    let Some(Json::Obj(mut items)) = std::str::from_utf8(v).ok().and_then(|t| text::json::parse(t).ok()) else { return v.to_vec() };
    if !items.iter().any(|(k, _)| k == "locked_until") {
        return v.to_vec();
    }
    items.retain(|(k, _)| k != "locked_until");
    Json::Obj(items).to_text().into_bytes()
}

/// The rows the system database of format 1 holds for the databases: `setting.db.NAME.FLAG` of its
/// settings keyspace and the helper's record `db.NAME` of its AI keyspace, as `(old key, old value)`
/// by database.  A value that is not text is left out (the move quarantines it).
pub fn held_rows_v1(old: &RawFile) -> Result<BTreeMap<String, Vec<(String, String)>>> {
    let mut held: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for_each_row(old, V1_SETTINGS, &mut |r| {
        if let (Ok(k), Ok(v)) = (std::str::from_utf8(&r.key), std::str::from_utf8(&r.value)) {
            if let SettingKey::Database { database, .. } = legacy_settings::classify(k) {
                held.entry(database).or_default().push((k.to_string(), v.to_string()));
            }
        }
        Ok(())
    })?;
    for_each_row(old, V1_AI, &mut |r| {
        if let (Ok(k), Ok(v)) = (std::str::from_utf8(&r.key), std::str::from_utf8(&r.value)) {
            if let AiKey::Database(db) = legacy_settings::classify_ai(k) {
                held.entry(db.clone()).or_default().push((format!("ai.db.{}", db), v.to_string()));
            }
        }
        Ok(())
    })?;
    Ok(held)
}

pub fn be32(n: u32) -> [u8; 4] {
    n.to_be_bytes()
}

/// The `QUARANTINE` row of a row of the old file that was not carried.
pub fn quarantine_row(old_ks: Keyspace, key: &[u8], value: &[u8], why: &str) -> RawRow {
    let mut k = be32(old_ks).to_vec();
    k.extend_from_slice(key);
    let j = catalog::jx::obj(vec![
        ("kind", catalog::jx::s("row")),
        ("keyspace", catalog::jx::n(old_ks as u64)),
        ("why", catalog::jx::s(why)),
        ("key", catalog::jx::s(&crypto::to_hex(key))),
        ("value", catalog::jx::s(&crypto::to_hex(value))),
    ]);
    RawRow { ks: ks::QUARANTINE, key: k, value: j.to_text().into_bytes() }
}

/// The `QUARANTINE` row of a fact that is not a row (a dropped alias, what an SD import left).
fn quarantine_fact(old_ks: Keyspace, key: &str, what: Json) -> RawRow {
    let mut k = be32(old_ks).to_vec();
    k.extend_from_slice(key.as_bytes());
    RawRow { ks: ks::QUARANTINE, key: k, value: what.to_text().into_bytes() }
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// True when `hay` (already lower case) holds `word` (lower case) as a whole word.
fn mentions(hay: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(i) = hay[from..].find(word) {
        let at = from + i;
        let before = hay[..at].chars().next_back();
        let after = hay[at + word.len()..].chars().next();
        if !before.is_some_and(word_char) && !after.is_some_and(word_char) {
            return true;
        }
        from = at + word.len().max(1);
        if from >= hay.len() {
            break;
        }
    }
    false
}

/// `v/<8 digits>/<rest>`: the version and the rest.
fn version_key(k: &[u8]) -> Option<(u64, &[u8])> {
    let rest = k.strip_prefix(b"v/")?;
    if rest.len() < 9 || !rest[..8].iter().all(u8::is_ascii_digit) || rest[8] != b'/' {
        return None;
    }
    let n: u64 = std::str::from_utf8(&rest[..8]).ok()?.parse().ok()?;
    Some((n, &rest[9..]))
}

/// What a row of the old programs keyspace is, in words, for a report.
fn describe_program_row(k: &[u8]) -> String {
    let text = String::from_utf8_lossy(k);
    if let Some((v, rest)) = version_key(k) {
        let rest = String::from_utf8_lossy(rest);
        return if let Some(p) = rest.strip_prefix("src/") {
            format!("deployed program {} (version {})", p, v)
        } else if let Some(f) = rest.strip_prefix("file/") {
            format!("deployed project file {} (version {})", f, v)
        } else if rest == "frozen" {
            format!("the frozen forms of version {}", v)
        } else {
            format!("deployment record {} of version {}", rest, v)
        };
    }
    if let Some(p) = text.strip_prefix("src/") {
        return format!("deployed program {}", p);
    }
    if let Some(j) = text.strip_prefix("job/") {
        return format!("job {}", j);
    }
    if text.starts_with("tbl\u{1}") {
        return "a saved table view".to_string();
    }
    text.into_owned()
}

/// Where a row of the old programs keyspace goes by the start of its key.
fn program_dest(k: &[u8]) -> Option<Keyspace> {
    if k == b"meta" {
        return Some(ks::DEPLOYMENT);
    }
    if let Some((_, rest)) = version_key(k) {
        return if rest.starts_with(b"src/") {
            Some(ks::PROGRAMS)
        } else if rest.starts_with(b"file/") {
            Some(ks::PROJECT_FILES)
        } else if rest == b"meta" {
            Some(ks::DEPLOY_VERSIONS)
        } else if rest == b"frozen" {
            Some(ks::DEPLOY_FROZEN)
        } else {
            None
        };
    }
    for (p, dest) in [
        (&b"src/"[..], ks::PROGRAMS),
        (b"appr/", ks::TRUST),
        (b"job/", ks::JOBS),
        (b"policy/", ks::JOB_POLICIES),
        (b"run/", ks::JOB_RUNS),
        (b"aud/", ks::APP_AUDIENCES),
        (b"tbl\x01", ks::APP_VIEWS),
        (b"bulkmeta/", ks::BULK_UNDO_META),
        (b"bulkrowsexp/", ks::BULK_PLAN_ROWS_EXPIRY),
        (b"bulkrows/", ks::BULK_PLAN_ROWS),
        (b"bulkplan/", ks::BULK_PLANS_USED),
        (b"bulk/", ks::BULK_UNDO),
    ] {
        if k.starts_with(p) {
            return Some(dest);
        }
    }
    None
}

/// A list name with its dots written as `_`.
fn list_name(name: &[u8]) -> Vec<u8> {
    name.iter().map(|b| if *b == b'.' { b'_' } else { *b }).collect()
}

/// What a bulk update's undo record says, with its time up: the move cannot carry the sealed rows it
/// would restore from (they are sealed under a format-1 key and name stored bytes that changed), so an
/// undo is refused as expired.  None when the value is not a record.
fn expired_meta(v: &[u8]) -> Option<Vec<u8>> {
    let mut j = text::json::parse(std::str::from_utf8(v).ok()?).ok()?;
    let Json::Obj(items) = &mut j else { return None };
    items.retain(|(k, _)| k != "expires" && k != "expired_by");
    items.push(("expires".into(), jx::n(0)));
    items.push(("expired_by".into(), jx::s("the move to storage format 2")));
    Some(j.to_text().into_bytes())
}

/// The saved list a header or chunk key of format 1 names: `(is chunk, owner, name, chunk bytes)`.
fn split_list_key(k: &[u8]) -> Option<(bool, &[u8], &[u8], &[u8])> {
    let (chunk, rest) = match k {
        [b'h', 0, rest @ ..] => (false, rest),
        [b'c', 0, rest @ ..] => (true, rest),
        _ => return None,
    };
    let z = rest.iter().position(|b| *b == 0)?;
    let (owner, rest) = (&rest[..z], &rest[z + 1..]);
    if !chunk {
        return Some((false, owner, rest, &[]));
    }
    let z = rest.iter().position(|b| *b == 0)?;
    let (name, n) = (&rest[..z], &rest[z + 1..]);
    (n.len() == 4).then_some((true, owner, name, n))
}

impl Layout {
    /// A saved list's header with the name of its file as the file is now called.
    fn header_value(&self, v: &[u8]) -> Vec<u8> {
        if self.file_map.is_empty() {
            return v.to_vec();
        }
        let Some(mut j) = std::str::from_utf8(v).ok().and_then(|t| text::json::parse(t).ok()) else { return v.to_vec() };
        let mut changed = false;
        if let Json::Obj(items) = &mut j {
            for (k, x) in items.iter_mut() {
                if k == "file" {
                    if let Json::Str(s) = x {
                        if let Some(n) = self.file_map.get(s.as_str()) {
                            *s = n.clone();
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed {
            j.to_text().into_bytes()
        } else {
            v.to_vec()
        }
    }

    /// The name a file had in format 1.
    pub fn old_name(&self, new: &str) -> String {
        self.file_map.iter().find(|(_, n)| n.as_str() == new).map_or_else(|| new.to_string(), |(o, _)| o.clone())
    }

    pub fn file_by_old(&self, old_ks: Keyspace) -> Option<&MovedFile> {
        self.by_old.get(&old_ks).map(|i| &self.files[*i])
    }

    /// True when the format-1 keyspace `k` is one of the small fixed ones the move reads whole.
    pub fn is_fixed_v1(&self, k: Keyspace) -> bool {
        matches!(k, V1_SEQUENCES | V1_USERS | V1_SETTINGS | V1_LISTS | V1_PROGRAMS | legacy::V1_CATALOG | legacy::V1_DEFS) || (self.system && matches!(k, V1_TOKENS | V1_APPROVALS | V1_AI))
    }

    /// The catalog the new file will hold (None when no file has a description).
    pub fn catalog_state(&self) -> Option<&State> {
        self.state.as_deref()
    }

    /// Reads the old file with no keys: what needs one (an encrypted date) refuses the move.
    /// `system` is true for the system database.
    pub fn read(old: &RawFile, system: bool) -> Result<Layout> {
        Layout::read_with(old, system, &MoveKeys::none())
    }

    /// Reads the old file.  `system` is true for the system database.
    pub fn read_with(old: &RawFile, system: bool, keys: &MoveKeys) -> Result<Layout> {
        let mut lay = Layout {
            system,
            files: Vec::new(),
            by_old: BTreeMap::new(),
            moved: BTreeMap::new(),
            renamed_lists: Vec::new(),
            renamed_names: Vec::new(),
            dotted_programs: Vec::new(),
            rewritten: Vec::new(),
            file_map: BTreeMap::new(),
            orphans: Vec::new(),
            counters: BTreeMap::new(),
            refusals: Vec::new(),
            keys: keys.clone(),
            state: None,
            iso_uses: Vec::new(),
            expired_bulk: Vec::new(),
            audit_entries: 0,
            dropped_found: Vec::new(),
            settings: SettingsMove::default(),
        };
        lay.read_catalog(old)?;
        lay.make_state();
        lay.read_settings(old)?;
        lay.scan_fixed(old)?;
        Ok(lay)
    }

    /// Reads the settings and the state of the old file into the records of format 2 (see `SettingsMove`).
    /// A known setting whose value does not read, or lies outside its range, REFUSES the move (the
    /// delivered value in its place could loosen what the administrator tightened; `settings-design.md`
    /// 3 said "dropped to the default", `storage-step.md` 1 says "never guesses": the move follows the
    /// second); a state value that does not read is kept in `QUARANTINE` (the person starts with none,
    /// which is what format 1 did with it too).
    fn read_settings(&mut self, old: &RawFile) -> Result<()> {
        let system = self.system;
        let mut sm = SettingsMove::default();
        let mut sys = Overrides::new();
        let mut dbo = Overrides::new();
        let mut cat = CatalogState::default();
        let mut have_cat = false;
        let mut signin: BTreeMap<String, Lock> = BTreeMap::new();
        let mut elevate: BTreeMap<String, Lock> = BTreeMap::new();
        let mut totp: BTreeMap<(String, String), u64> = BTreeMap::new();
        let mut refusals: Vec<String> = Vec::new();
        for_each_row(old, V1_SETTINGS, &mut |r| {
            let id = (V1_SETTINGS, r.key.clone());
            let Ok(key) = std::str::from_utf8(&r.key) else {
                sm.why.insert(id, "a key that is not text".into());
                return Ok(());
            };
            let why = |sm: &mut SettingsMove, m: &str| {
                sm.why.insert(id.clone(), m.to_string());
            };
            match legacy_settings::classify(key) {
                SettingKey::System(def) if system => match legacy_settings::old_value(def, &r.value) {
                    Ok(v) => {
                        sys.set(def, v);
                        sm.handled.insert(id.clone());
                    }
                    Err(m) => refusals.push(format!("the system setting {} ({}): {}; set it to a valid value with the previous build, or remove it, and move again", key, def.name, m)),
                },
                SettingKey::Database { database, def } if system => match legacy_settings::old_value(def, &r.value) {
                    Ok(_) if !settings::valid_name(&database) => why(&mut sm, "a switch of a database whose name no database can have"),
                    Ok(_) => {
                        sm.held.entry(database).or_default().push((key.to_string(), String::from_utf8_lossy(&r.value).into_owned()));
                        sm.handled.insert(id.clone());
                    }
                    Err(m) => refusals.push(format!("the switch {} ({} of database {}): {}; set it to a valid value with the previous build, or remove it, and move again", key, def.name, database, m)),
                },
                SettingKey::System(_) | SettingKey::Database { .. } => why(&mut sm, "a setting of the system database found in a database that is not the system database"),
                SettingKey::SigninFail(u) if system => match legacy_settings::old_count(&r.value) {
                    Some(n) => {
                        signin.entry(u).or_default().failures = n;
                        sm.handled.insert(id.clone());
                    }
                    None => why(&mut sm, "a count of failed sign-ins that is not a number (the person starts with none, as format 1 read it)"),
                },
                SettingKey::ElevFail(u) if system => match legacy_settings::old_elevate(&r.value) {
                    Some((n, until)) => {
                        let e = elevate.entry(u).or_default();
                        e.failures = n;
                        e.locked_until = until;
                        sm.handled.insert(id.clone());
                    }
                    None => why(&mut sm, "an elevation lock that does not read as `count,until` (the person starts with none, as format 1 read it)"),
                },
                SettingKey::Totp { purpose, user } if system => match legacy_settings::old_step(&r.value) {
                    Some(n) => {
                        totp.insert((purpose, user), n);
                        sm.handled.insert(id.clone());
                    }
                    None => why(&mut sm, "a second-factor step that is not a number (format 1 read it as none)"),
                },
                SettingKey::SigninFail(_) | SettingKey::ElevFail(_) | SettingKey::Totp { .. } => why(&mut sm, "security state found in a database that is not the system database"),
                SettingKey::CatalogVersion => match <[u8; 8]>::try_from(r.value.as_slice()) {
                    Ok(b) => {
                        cat.version = u64::from_be_bytes(b);
                        have_cat = true;
                        sm.handled.insert(id.clone());
                    }
                    Err(_) => refusals.push("catalog.version is not 8 bytes: the catalog's change count is damaged; the move never guesses it".to_string()),
                },
                SettingKey::CatalogIndexFormat => match <[u8; 8]>::try_from(r.value.as_slice()) {
                    Ok(b) => {
                        cat.index_format = Some(u64::from_be_bytes(b));
                        have_cat = true;
                        sm.handled.insert(id.clone());
                    }
                    Err(_) => refusals.push("catalog.index_format is not 8 bytes: the text index format is damaged; the move never guesses it".to_string()),
                },
                SettingKey::CatalogTimezone => {
                    let def = settings::find("time_zone").expect("in the registry");
                    match std::str::from_utf8(&r.value).map_err(|_| "not text".to_string()).and_then(|t| def.parse(t)) {
                        Ok(v) => {
                            dbo.set(def, v);
                            sm.handled.insert(id.clone());
                        }
                        Err(m) => refusals.push(format!("catalog.timezone ({:?}): {}; set the time zone again with the previous build (`tfmd catalog timezone`) and move again", String::from_utf8_lossy(&r.value), m)),
                    }
                }
                SettingKey::ArchiveSeq => {}
                SettingKey::Unknown => {}
            }
            Ok(())
        })?;
        if system {
            for_each_row(old, V1_USERS, &mut |r| {
                if let Some(Json::Obj(items)) = std::str::from_utf8(&r.value).ok().and_then(|t| text::json::parse(t).ok()) {
                    if let Some(until) = items.iter().find(|(k, _)| k == "locked_until").and_then(|(_, v)| if let Json::Num(n) = v { n.parse::<u64>().ok() } else { None }) {
                        if until > 0 {
                            signin.entry(String::from_utf8_lossy(&r.key).into_owned()).or_default().locked_until = until;
                        }
                    }
                }
                Ok(())
            })?;
            for_each_row(old, V1_AI, &mut |r| {
                let id = (V1_AI, r.key.clone());
                let Ok(key) = std::str::from_utf8(&r.key) else { return Ok(()) };
                match legacy_settings::classify_ai(key) {
                    AiKey::Limits => match legacy_settings::ai_limits(&r.value) {
                        Ok(list) => {
                            for (def, v) in list {
                                sys.set(def, v);
                            }
                            sm.handled.insert(id);
                        }
                        Err(problems) => refusals.extend(problems.into_iter().map(|p| format!("{}; set it with the previous build, or remove it, and move again", p))),
                    },
                    AiKey::Database(db) => match legacy_settings::ai_database(&r.value) {
                        Ok(_) if !settings::valid_name(&db) => {
                            sm.why.insert(id, "the AI helper's record of a database whose name no database can have".into());
                        }
                        Ok(_) => {
                            sm.held.entry(db.clone()).or_default().push((format!("ai.db.{}", db), String::from_utf8_lossy(&r.value).into_owned()));
                            sm.handled.insert(id);
                        }
                        Err(m) => refusals.push(format!("the AI helper's record of database {}: {}; set it with the previous build, or remove it, and move again", db, m)),
                    },
                    AiKey::Other => {}
                }
                Ok(())
            })?;
        } else {
            // a database takes its switches from the rows the system database holds for it
            let (held, problems) = legacy_settings::db_overrides(&self.keys.held());
            refusals.extend(problems.into_iter().map(|p| format!("the system database holds an old switch for this database that does not read ({}); fix it with the previous build and move again", p)));
            for (name, v) in held.iter() {
                let def = settings::find(name).expect("in the registry");
                dbo.set(def, v.clone());
            }
            if !self.keys.held().is_empty() {
                sm.lines.push(format!("taken from the system database's holding record: {} old row(s)", self.keys.held().len()));
            }
        }
        self.refusals.extend(refusals);

        // the records
        let mut rows: Vec<RawRow> = Vec::new();
        if !sys.is_empty() {
            rows.push(RawRow { ks: ks::SYS_SETTINGS, key: settings::KEY.to_vec(), value: sys.encode(Scope::System) });
            sm.lines.push(format!("system settings that differ from the delivered ones: {}", describe_overrides(&sys)));
        }
        if !dbo.is_empty() {
            rows.push(RawRow { ks: ks::DB_SETTINGS, key: settings::KEY.to_vec(), value: dbo.encode(Scope::Database) });
            sm.lines.push(format!("database settings that differ from the delivered ones: {}", describe_overrides(&dbo)));
        }
        if have_cat {
            rows.push(RawRow { ks: ks::CATALOG_STATE, key: settings::state::CATALOG_KEY.to_vec(), value: settings::state::encode_catalog(&cat) });
            sm.lines.push(format!("catalog state: {} change(s) made, text index format {}", cat.version, cat.index_format.map_or("not recorded".to_string(), |f| f.to_string())));
        }
        let mut locks = (0u64, 0u64, 0u64);
        for (user, l) in &signin {
            if !l.is_clear() {
                rows.push(RawRow { ks: ks::SIGNIN_STATE, key: user.as_bytes().to_vec(), value: settings::state::encode_lock(LockKind::Signin, l) });
                locks.0 += 1;
            }
        }
        for (user, l) in &elevate {
            if !l.is_clear() {
                rows.push(RawRow { ks: ks::ELEVATE_STATE, key: user.as_bytes().to_vec(), value: settings::state::encode_lock(LockKind::Elevate, l) });
                locks.1 += 1;
            }
        }
        for ((purpose, user), step) in &totp {
            if *step > 0 {
                rows.push(RawRow { ks: ks::TOTP_STEPS, key: settings::state::totp_key(purpose, user), value: settings::state::encode_totp(*step) });
                locks.2 += 1;
            }
        }
        if system {
            sm.lines.push(format!("security state kept off the user records: {} sign-in lock-out record(s), {} elevation lock record(s), {} second-factor step(s)", locks.0, locks.1, locks.2));
        }
        for (db, held_rows) in &sm.held {
            let h = legacy_settings::Held { database: db.clone(), rows: held_rows.clone() };
            rows.push(RawRow { ks: ks::SETTINGS_HOLDING, key: db.as_bytes().to_vec(), value: legacy_settings::encode_held(&h) });
        }
        if !sm.held.is_empty() {
            sm.lines.push(format!(
                "switches of {} database(s) held in SETTINGS_HOLDING until each has moved to storage format 2 and taken its own: {}",
                sm.held.len(),
                sm.held.iter().map(|(d, r)| format!("{} ({} row(s))", d, r.len())).collect::<Vec<_>>().join(", ")
            ));
        }
        sm.rows = rows;
        self.settings = sm;
        Ok(())
    }

    /// The catalog of the moved files, as `catalog::State` holds it: what a stored computed field
    /// is computed from.  Only when some file has stored computed fields over temporal ones.
    fn make_state(&mut self) {
        if !self.files.iter().any(|f| f.recompute) {
            return;
        }
        let mut st = State::default();
        for f in &self.files {
            st.files.insert(f.name.clone(), FileMeta { row: f.row.clone(), def: f.def.clone() });
        }
        st.rebuild_reverse();
        st.rebuild_built();
        self.state = Some(Arc::new(st));
    }

    /// The moved file whose records are in the new keyspace `new_ks`.
    pub fn file_by_new(&self, new_ks: Keyspace) -> Option<&MovedFile> {
        self.files.iter().find(|f| f.new_ks == new_ks)
    }

    fn read_catalog(&mut self, old: &RawFile) -> Result<()> {
        let mut rows: Vec<(String, legacy::Row)> = Vec::new();
        for_each_row(old, legacy::V1_CATALOG, &mut |r| {
            match legacy::parse_row(&r.key, &r.value) {
                Some(row) => rows.push((row.name.clone(), row)),
                None => self.orphans.push(quarantine_row(legacy::V1_CATALOG, &r.key, &r.value, "not a catalog row of a file")),
            }
            Ok(())
        })?;
        let mut defs: BTreeMap<String, String> = BTreeMap::new();
        for_each_row(old, legacy::V1_DEFS, &mut |r| {
            match std::str::from_utf8(&r.value) {
                Ok(t) => {
                    defs.insert(String::from_utf8_lossy(&r.key).into_owned(), t.to_string());
                }
                Err(_) => self.orphans.push(quarantine_row(legacy::V1_DEFS, &r.key, &r.value, "a definition that is not text")),
            }
            Ok(())
        })?;
        for (name, row) in rows {
            let (old_def, aliases) = match defs.remove(&name) {
                None => (None, Vec::new()),
                Some(text) => match legacy::parse_def(&text) {
                    Some((d, a)) => (Some(d), a),
                    None => {
                        self.refusals.push(format!("{}: its definition cannot be read; the move does not carry what it cannot read (`tfmd dump` of the old file shows it)", name));
                        (None, Vec::new())
                    }
                },
            };
            let file = self.moved_file(&name, row, old_def, aliases);
            let i = self.files.len();
            if let Some(prev) = self.by_old.insert(file.old_ks, i) {
                self.refusals.push(format!("{} and {} are both in keyspace {}", self.files[prev].name, file.name, file.old_ks));
            }
            self.files.push(file);
        }
        for (name, text) in defs {
            self.orphans.push(quarantine_row(legacy::V1_DEFS, name.as_bytes(), text.as_bytes(), "a definition of no file"));
        }
        self.rename_dotted();
        self.scan_orphan_positions(old)?;
        Ok(())
    }

    /// Format 1 does not say which positions held a field that was dropped (the data it left stays in
    /// the records).  Every position of a record that holds data, has no field and is not encrypted is
    /// taken as such: it is added to the file's dropped positions (never given to a new field, named or
    /// not) and listed, so a new field never shows what a dropped one left.
    fn scan_orphan_positions(&mut self, old: &RawFile) -> Result<()> {
        for i in 0..self.files.len() {
            let old_ks = self.files[i].old_ks;
            let Some(def) = &self.files[i].def else { continue };
            let known: BTreeSet<u32> = def.fields.iter().filter(|f| f.pos > 0).map(|f| f.pos).chain(self.files[i].row.encrypted.iter().copied()).collect();
            let mut found: BTreeSet<u32> = BTreeSet::new();
            for_each_row(old, old_ks, &mut |r| {
                for (n, cell) in r.value.split(|&b| b == record::FIELD_MARK).enumerate() {
                    let pos = n as u32 + 1;
                    if !cell.is_empty() && !known.contains(&pos) {
                        found.insert(pos);
                    }
                }
                Ok(())
            })?;
            if found.is_empty() {
                continue;
            }
            let name = self.files[i].name.clone();
            if let Some(d) = self.files[i].def.as_mut() {
                for p in &found {
                    if !d.dropped_pos.contains(p) {
                        d.dropped_pos.push(*p);
                    }
                }
                d.dropped_pos.sort_unstable();
                d.next_pos = d.next_pos.max(found.iter().next_back().copied().unwrap_or(0) + 1);
            }
            self.dropped_found.push((name, found.into_iter().collect()));
        }
        Ok(())
    }

    /// A name holds no dot: a dotted file, field, reverse or group name is written with `_`.  What
    /// the catalog itself says of the old name (a ref's target and key, a computed expression, a
    /// column list) is rewritten; a rename that meets a name already used refuses the move.
    fn rename_dotted(&mut self) {
        let mut fmap: BTreeMap<String, String> = BTreeMap::new();
        for f in &self.files {
            if f.name.contains('.') {
                fmap.insert(f.name.clone(), undot(&f.name));
            }
        }
        // a file name that would meet another (any case)
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        for f in &self.files {
            let new = fmap.get(&f.name).cloned().unwrap_or_else(|| f.name.clone());
            if let Some(other) = seen.insert(new.to_lowercase(), f.name.clone()) {
                self.refusals.push(format!("the files {} and {} would both be named {} (a name holds no dot): rename one first", other, f.name, new));
            }
        }
        let mut field_maps: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut renames: Vec<RenamedName> = Vec::new();
        for f in &self.files {
            let new_file = fmap.get(&f.name).cloned().unwrap_or_else(|| f.name.clone());
            if let Some(n) = fmap.get(&f.name) {
                renames.push(RenamedName { kind: "file", file: n.clone(), old: f.name.clone(), new: n.clone(), needs: vec![f.name.to_lowercase()], referrers: Vec::new() });
            }
            let Some(d) = &f.def else { continue };
            let mut m = BTreeMap::new();
            for fld in &d.fields {
                if fld.name.contains('.') {
                    m.insert(fld.name.clone(), undot(&fld.name));
                    renames.push(RenamedName { kind: "field", file: new_file.clone(), old: fld.name.clone(), new: undot(&fld.name), needs: vec![f.name.to_lowercase(), fld.name.to_lowercase()], referrers: Vec::new() });
                }
            }
            field_maps.insert(f.name.clone(), m);
        }
        // reverse names are names in the file they point at
        let mut reverse_names: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for f in &self.files {
            let Some(d) = &f.def else { continue };
            for fld in &d.fields {
                if let Some(r) = &fld.refspec {
                    let target_new = fmap.get(&r.file).cloned().unwrap_or_else(|| r.file.clone());
                    reverse_names.entry(target_new.clone()).or_default().push(undot(&r.reverse));
                    if r.reverse.contains('.') {
                        renames.push(RenamedName { kind: "reverse name", file: target_new, old: r.reverse.clone(), new: undot(&r.reverse), needs: vec![r.reverse.to_lowercase(), r.file.to_lowercase()], referrers: Vec::new() });
                    }
                }
            }
        }
        let mut refusals: Vec<String> = Vec::new();
        let mut rewritten: Vec<String> = Vec::new();
        for f in &mut self.files {
            let new_file = fmap.get(&f.name).cloned().unwrap_or_else(|| f.name.clone());
            let mine = field_maps.get(&f.name).cloned().unwrap_or_default();
            if let Some(d) = f.def.as_mut() {
                // every name of the file, after the renames, is told apart (any case)
                let mut names: Vec<String> = d.fields.iter().map(|x| mine.get(&x.name).cloned().unwrap_or_else(|| x.name.clone())).collect();
                names.extend(d.id_name.iter().map(|n| undot(n)));
                names.extend(reverse_names.get(&new_file).cloned().unwrap_or_default());
                let mut lower: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
                lower.sort();
                for w in lower.windows(2) {
                    if w[0] == w[1] {
                        refusals.push(format!("{}: two names would both be {} (a name holds no dot): rename one first", new_file, w[0]));
                    }
                }
                let mut said: Vec<String> = Vec::new();
                for x in d.fields.iter_mut() {
                    if let Some(n) = mine.get(&x.name) {
                        x.name = n.clone();
                    }
                    if let Some(c) = x.computed.as_mut() {
                        let mut e = c.expr.clone();
                        for (o, n) in &mine {
                            e = replace_word(&e, o, n);
                        }
                        if e != c.expr {
                            said.push(format!("computed field {} of {}: the expression was rewritten", x.name, new_file));
                            c.expr = e;
                        }
                    }
                    if let Some(r) = x.refspec.as_mut() {
                        let target_map = field_maps.get(&r.file).cloned().unwrap_or_default();
                        r.key = r.key.iter().map(|k| target_map.get(k).cloned().unwrap_or_else(|| k.clone())).collect();
                        r.via = r.via.iter().map(|k| mine.get(k).cloned().unwrap_or_else(|| k.clone())).collect();
                        r.reverse = undot(&r.reverse);
                        if let Some(n) = fmap.get(&r.file) {
                            r.file = n.clone();
                        }
                    }
                    if let Some(g) = x.group.as_mut() {
                        *g = undot(g);
                    }
                }
                for g in d.groups.iter_mut() {
                    if g.name.contains('.') {
                        renames.push(RenamedName { kind: "group", file: new_file.clone(), old: g.name.clone(), new: undot(&g.name), needs: vec![f.name.to_lowercase(), g.name.to_lowercase()], referrers: Vec::new() });
                    }
                    g.name = undot(&g.name);
                    if let Some(p) = g.parent.as_mut() {
                        *p = undot(p);
                    }
                }
                for l in d.column_lists.iter_mut() {
                    for c in l.columns.iter_mut() {
                        if let Some(n) = mine.get(c.as_str()) {
                            said.push(format!("column list {} of {}: {} was written {}", l.name, new_file, c, n));
                            *c = n.clone();
                        }
                    }
                }
                if let Some(n) = d.id_name.as_mut() {
                    *n = undot(n);
                }
                d.name = new_file.clone();
                rewritten.extend(said);
            }
            for a in f.aliases.iter_mut() {
                if let Some(n) = fmap.get(&a.file) {
                    a.file = n.clone();
                }
                if let Some(n) = mine.get(&a.field) {
                    a.field = n.clone();
                }
            }
            f.row.name = new_file.clone();
            f.name = new_file;
        }
        self.refusals.extend(refusals);
        self.rewritten = rewritten;
        self.file_map = fmap;
        self.renamed_names = renames;
    }

    fn moved_file(&mut self, name: &str, row: legacy::Row, old_def: Option<FileDef>, aliases: Vec<LegacyAlias>) -> MovedFile {
        let old_ks = row.ks;
        let new_ks = old_ks.saturating_add(SHIFT);
        if old_ks < legacy::V1_FIRST_USER || old_ks & 0x8000_0000 != 0 {
            self.refusals.push(format!("{} is in keyspace {}, which is not a file's keyspace in format 1 (files start at {})", name, old_ks, legacy::V1_FIRST_USER));
        } else if new_ks > catalog::state::MAX_FILE_KS {
            self.refusals.push(format!("{} is in keyspace {}: format 2 numbers a file up to {} (a file would become {})", name, old_ks, catalog::state::MAX_FILE_KS, new_ks));
        }
        if self.system && (V1_TOKENS..=V1_AI).contains(&old_ks) {
            self.refusals.push(format!("{} is in keyspace {}, which the system database uses for its own records", name, old_ks));
        }
        let mut notes = Vec::new();
        let mut def = old_def.clone();
        if let Some(d) = def.as_mut() {
            for g in d.fields.iter().filter_map(|f| f.group.clone()).collect::<Vec<_>>() {
                if !d.groups.iter().any(|x| x.name == g) {
                    d.groups.push(GroupDef { name: g, parent: None });
                }
            }
            fix_positions(d, &mut notes);
            let orphans: Vec<u32> = d.indexes.keys().copied().filter(|fid| d.field_by_id(*fid).is_none()).collect();
            for fid in orphans {
                d.indexes.remove(&fid);
                notes.push(format!("{}: an index was declared for field id {}, which the file does not have: its entries are kept whole in QUARANTINE", name, fid));
            }
            let top = row.encrypted.iter().copied().max().unwrap_or(0);
            d.next_pos = d.next_pos.max(top + 1);
            for (fid, _) in d.indexes.iter() {
                if *fid > V1_MAX_INDEXED_FIELD_ID {
                    self.refusals.push(format!(
                        "{}: field id {} has an index, and format 1 kept the indexes of field ids above {} in keyspaces shared with other fields: drop that index (`tfmd catalog index DB {} FIELD --off`) and make it again",
                        name, fid, V1_MAX_INDEXED_FIELD_ID, name
                    ));
                }
            }
        }
        // The file's id (derived from the database's key and the file's old number, so a move of a
        // copy of the same database gives the same one) and the key id of each encrypted position:
        // the id of the stored field described there, else the loose one.
        let mut file_row = FileRow { name: name.to_string(), ks: new_ks, id: self.keys.file_id(old_ks), sensitive: row.sensitive, encrypted: row.encrypted.clone(), key_fids: BTreeMap::new() };
        let mut enc: Vec<EncField> = Vec::new();
        for pos in &row.encrypted {
            let field = def.as_ref().and_then(|d| d.fields.iter().find(|f| f.pos == *pos && f.computed.is_none()));
            let key_fid = field.map_or(catalog::state::LOOSE_KEY_FID + pos, |f| f.id);
            file_row.set_key_fid(*pos, key_fid);
            enc.push(EncField { pos: *pos, key_fid, name: field.map_or_else(|| format!("position {}", pos), |f| f.name.clone()) });
        }
        let dropped: Vec<DroppedAlias> = aliases
            .into_iter()
            .map(|a| {
                let mut referrers = Vec::new();
                if let Some(d) = &old_def {
                    let lower = a.name.to_lowercase();
                    for f in d.fields.iter().filter(|f| f.computed.is_some()) {
                        if f.computed.as_ref().is_some_and(|c| mentions(&c.expr.to_lowercase(), &lower)) {
                            referrers.push(format!("computed field {} of {}", f.name, name));
                        }
                    }
                    for l in &d.column_lists {
                        if l.columns.iter().any(|c| c.eq_ignore_ascii_case(&a.name)) {
                            referrers.push(format!("column list {} of {}", l.name, name));
                        }
                    }
                }
                DroppedAlias { file: name.to_string(), field: a.field, alias: a.name, heading: a.heading, width: a.width, pattern: a.pattern, referrers }
            })
            .collect();
        let trivial = |s: &str| s.is_empty() || s == "0";
        let sd = (!(trivial(&row.records_written) && trivial(&row.sd_next_seq) && trivial(&row.sd_flags) && row.sd_trigger.is_empty())).then(|| SdLeftover {
            file: name.to_string(),
            records_written: row.records_written.clone(),
            next_seq: row.sd_next_seq.clone(),
            flags: row.sd_flags.clone(),
            trigger: row.sd_trigger.clone(),
        });
        // The values the move rewrites: the stored date, time and datetime fields (a virtual computed
        // field has no position and holds nothing).
        let temporal: Vec<TemporalField> = def
            .as_ref()
            .map(|d| d.fields.iter().filter(|f| f.ty.is_temporal() && f.pos > 0).map(|f| TemporalField { def: f.clone(), encrypted: file_row.encrypted.contains(&f.pos) }).collect())
            .unwrap_or_default();
        let recompute = !temporal.is_empty() && def.as_ref().is_some_and(|d| d.fields.iter().any(|f| f.is_stored_computed() && f.pos > 0));
        // refs that match the target's id: their values are ids, written in NFC from now on
        let id_refs: Vec<u32> = def
            .as_ref()
            .map(|d| d.fields.iter().filter(|f| f.pos > 0 && f.computed.is_none() && f.refspec.as_ref().is_some_and(|r| r.key.is_empty())).map(|f| f.id).collect())
            .unwrap_or_default();
        // The indexes made again from the moved records: those on a date, time or datetime, on a
        // stored computed field of a file whose dates change, on an encrypted field (a blind index is a
        // keyed hash, and the key it hashes with is new) and on a ref by id (its values are written in NFC).
        let rebuild: Vec<u32> = def
            .as_ref()
            .map(|d| {
                d.indexes
                    .keys()
                    .copied()
                    .filter(|fid| {
                        d.field_by_id(*fid).is_some_and(|f| {
                            f.pos > 0 && (f.ty.is_temporal() || (recompute && f.is_stored_computed()) || file_row.encrypted.contains(&f.pos) || id_refs.contains(&f.id))
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !enc.is_empty() && self.keys.is_none() {
            let names: Vec<String> = enc.iter().map(|e| e.name.clone()).collect();
            self.refusals.push(format!(
                "{}.{}: an encrypted field, and this move holds no master key to open it with, so its values cannot be sealed again (move the database with `tfmd db migrate DATABASE`, which has the master key)",
                name,
                names.join(", ")
            ));
        }
        MovedFile { name: name.to_string(), old_ks, new_ks, row: file_row, def, old_def, aliases: dropped, sd, notes, temporal, rebuild, recompute, enc, id_refs }
    }

    /// Reads the small keyspaces of format 1 whole: counts where their rows go, finds what names
    /// the aliases, the saved lists to rename, the counters, and two rows that would meet.
    fn scan_fixed(&mut self, old: &RawFile) -> Result<()> {
        let mut seen: HashSet<(Keyspace, Vec<u8>)> = HashSet::new();
        let mut names: BTreeMap<(Vec<u8>, Vec<u8>), Vec<u8>> = BTreeMap::new();
        let mut collisions: Vec<String> = Vec::new();
        let mut renamed: Vec<RenamedList> = Vec::new();
        let mut counters: BTreeMap<Keyspace, u64> = BTreeMap::new();
        let wants_referrers = self.files.iter().any(|f| !f.aliases.is_empty());
        let mut referred: Vec<(usize, usize, String)> = Vec::new();
        let mut renamed_hits: Vec<(usize, String)> = Vec::new();
        let mut dotted: BTreeSet<String> = BTreeSet::new();
        let mut iso: Vec<IsoUse> = Vec::new();
        let mut expired: Vec<String> = Vec::new();
        let mut spaces: Vec<Keyspace> = vec![V1_SEQUENCES, V1_USERS, V1_SETTINGS, V1_LISTS, V1_PROGRAMS];
        if self.system {
            spaces.extend([V1_TOKENS, V1_APPROVALS, V1_AI]);
        }
        let this = &*self;
        let mut moved: BTreeMap<(Keyspace, Keyspace), u64> = BTreeMap::new();
        for sp in spaces {
            for_each_row(old, sp, &mut |r| {
                let out = this.route(r.clone());
                let dest = match &out {
                    Routed::Put(x) => x.ks,
                    Routed::Quarantine(x) => x.ks,
                    Routed::Many(v) => v.first().map_or(0, |x| x.ks),
                    Routed::Consumed | Routed::Refused(_) => 0,
                };
                *moved.entry((sp, dest)).or_insert(0) += 1;
                match &out {
                    Routed::Put(x) | Routed::Quarantine(x) => {
                        // Chunks of one list are told apart by their number; two lists that meet are
                        // told apart at their headers (below).
                        if x.ks != ks::LIST_CHUNKS && x.ks != ks::LIST_HEADERS && !seen.insert((x.ks, x.key.clone())) {
                            collisions.push(format!(
                                "two rows of keyspace {} become the same row of {} ({})",
                                sp,
                                ks::info_of(x.ks).map_or("?", |i| i.name),
                                String::from_utf8_lossy(&x.key[..x.key.len().min(60)]).replace('\0', "/")
                            ));
                        }
                    }
                    Routed::Consumed | Routed::Many(_) | Routed::Refused(_) => {}
                }
                if sp == V1_LISTS {
                    if let Some((false, owner, name, _)) = split_list_key(&r.key) {
                        let new = list_name(name);
                        if let Some(first) = names.insert((owner.to_vec(), new.clone()), name.to_vec()) {
                            collisions.push(format!(
                                "the saved lists {} and {} of {} would both be named {} (a dot is written _): delete one (DELETE /dbs/DB/results/NAME) and save it again under another name",
                                String::from_utf8_lossy(&first),
                                String::from_utf8_lossy(name),
                                String::from_utf8_lossy(owner),
                                String::from_utf8_lossy(&new)
                            ));
                        }
                        if new != name {
                            renamed.push(RenamedList { owner: String::from_utf8_lossy(owner).into_owned(), old: String::from_utf8_lossy(name).into_owned(), new: String::from_utf8_lossy(&new).into_owned() });
                        }
                    }
                }
                if sp == V1_SEQUENCES {
                    if let Some(n) = r.key.strip_prefix(b"id:").and_then(|d| std::str::from_utf8(d).ok()).and_then(|d| d.parse::<Keyspace>().ok()) {
                        if let (true, Ok(b)) = (this.by_old.contains_key(&n), <[u8; 8]>::try_from(r.value.as_slice())) {
                            counters.insert(n, u64::from_be_bytes(b));
                        }
                    }
                }
                if sp == V1_PROGRAMS {
                    // a program deployed under a name with a dot
                    let name = if let Some((_, rest)) = version_key(&r.key) { rest.strip_prefix(b"src/").map(|n| n.to_vec()) } else { r.key.strip_prefix(b"src/").map(|n| n.to_vec()) };
                    if let Some(n) = name.map(|n| String::from_utf8_lossy(&n).into_owned()).filter(|n| n.contains('.')) {
                        dotted.insert(n);
                    }
                }
                if sp == V1_PROGRAMS {
                    let key = String::from_utf8_lossy(&r.key).into_owned();
                    match program_dest(&r.key) {
                        Some(ks::BULK_UNDO_META) => expired.push(format!("the undo of bulk update {}", key.trim_start_matches("bulkmeta/"))),
                        Some(ks::BULK_PLAN_ROWS) => expired.push(format!("the rows of pending bulk plan {}", key.trim_start_matches("bulkrows/"))),
                        _ => {}
                    }
                }
                if sp == V1_PROGRAMS && matches!(program_dest(&r.key), Some(ks::PROGRAMS | ks::PROJECT_FILES | ks::JOBS | ks::APP_VIEWS)) {
                    // a date, time or datetime written in ISO form by a person
                    if let Ok(t) = std::str::from_utf8(&r.value) {
                        let literals = dates::iso_literals(t, 5);
                        if !literals.is_empty() {
                            iso.push(IsoUse { place: describe_program_row(&r.key), literals });
                        }
                    }
                }
                if (wants_referrers || !this.renamed_names.is_empty()) && sp == V1_PROGRAMS {
                    let lower = String::from_utf8_lossy(&r.value).to_lowercase();
                    for (fi, f) in this.files.iter().enumerate() {
                        let old_file = this.old_name(&f.name).to_lowercase();
                        if f.aliases.is_empty() || !mentions(&lower, &old_file) {
                            continue;
                        }
                        for (ai, a) in f.aliases.iter().enumerate() {
                            if mentions(&lower, &a.alias.to_lowercase()) {
                                referred.push((fi, ai, describe_program_row(&r.key)));
                            }
                        }
                    }
                    for (ri, rn) in this.renamed_names.iter().enumerate() {
                        if rn.needs.iter().all(|w| mentions(&lower, w)) {
                            renamed_hits.push((ri, describe_program_row(&r.key)));
                        }
                    }
                }
                Ok(())
            })?;
        }
        self.moved = moved;
        self.refusals.extend(collisions);
        self.renamed_lists = renamed;
        self.dotted_programs = dotted.into_iter().collect();
        self.iso_uses = iso;
        self.expired_bulk = expired;
        for (ri, label) in renamed_hits {
            let r = &mut self.renamed_names[ri].referrers;
            if r.len() < MAX_REFERRERS {
                r.push(label);
            } else if r.len() == MAX_REFERRERS {
                r.push("and more".to_string());
            }
        }
        for (fi, ai, label) in referred {
            let a = &mut self.files[fi].aliases[ai];
            if a.referrers.len() < MAX_REFERRERS {
                a.referrers.push(label);
            } else if a.referrers.len() == MAX_REFERRERS {
                a.referrers.push("and more".to_string());
            }
        }
        // The counter each file continues from: what the API made, or the SD file's, the larger.
        for f in &self.files {
            let sd = f.sd.as_ref().and_then(|s| s.next_seq.parse::<u64>().ok()).filter(|n| *n > 0).map(|n| n - 1);
            let have = counters.get(&f.old_ks).copied();
            if let Some(c) = have.into_iter().chain(sd).max() {
                self.counters.insert(f.old_ks, c);
            }
        }
        Ok(())
    }

    /// The rows the move writes that no row of the old file gives: the `file/1` records, the
    /// counters, and the quarantined facts (the dropped aliases, what an SD import left, the
    /// catalog rows and definitions that belong to no file).
    pub fn synthetic(&self) -> Vec<RawRow> {
        let mut out = Vec::new();
        for f in &self.files {
            let rec = filerec::encode(&f.row, f.def.as_ref());
            out.push(RawRow { ks: ks::FILES, key: f.name.as_bytes().to_vec(), value: rec.into_bytes() });
            if let Some(c) = self.counters.get(&f.old_ks) {
                out.push(RawRow { ks: ks::SEQUENCES, key: format!("id:{}", f.new_ks).into_bytes(), value: c.to_be_bytes().to_vec() });
            }
            for a in &f.aliases {
                let mut items = vec![
                    ("kind", jx::s("alias")),
                    ("file", jx::s(&a.file)),
                    ("field", jx::s(&a.field)),
                    ("alias", jx::s(&a.alias)),
                    ("referrers", jx::arr_s(a.referrers.iter().map(|s| s.as_str()))),
                ];
                if let Some(h) = &a.heading {
                    items.push(("heading", jx::s(h)));
                }
                if let Some(w) = a.width {
                    items.push(("width", jx::n(w as u64)));
                }
                if let Some(p) = &a.pattern {
                    items.push(("pattern", jx::s(p)));
                }
                out.push(quarantine_fact(legacy::V1_DEFS, &format!("{}/alias/{}", a.file, a.alias), jx::obj(items)));
            }
            if let Some(s) = &f.sd {
                let what = jx::obj(vec![
                    ("kind", jx::s("sd-header")),
                    ("file", jx::s(&s.file)),
                    ("records_written", jx::s(&s.records_written)),
                    ("next_sequential_id", jx::s(&s.next_seq)),
                    ("flags", jx::s(&s.flags)),
                    ("trigger", jx::s(&s.trigger)),
                ]);
                out.push(quarantine_fact(legacy::V1_CATALOG, &format!("{}/sd-header", s.file), what));
            }
        }
        out.extend(self.orphans.iter().cloned());
        // the settings records, the state records and what the system database holds for the databases
        out.extend(self.settings.rows.iter().cloned());
        // the database's id, and the write-once record of the move
        out.push(RawRow { ks: ks::DB_ID, key: b"db_id".to_vec(), value: self.keys.db_id().into_bytes() });
        out.push(RawRow { ks: ks::MOVE_RECORD, key: b"move".to_vec(), value: self.move_record().to_text().into_bytes() });
        out
    }

    /// What the database keeps of this move (`MoveRecord`): the maps the read-only opener of the
    /// audit's format-1 bodies needs.
    pub fn move_record(&self) -> MoveRecord {
        let files = self
            .files
            .iter()
            .map(|f| {
                let mut fields: Vec<MovedField> = Vec::new();
                if let Some(d) = &f.def {
                    for x in d.fields.iter().filter(|x| x.pos > 0 && x.computed.is_none()) {
                        let encrypted = f.row.encrypted.contains(&x.pos);
                        fields.push(MovedField { pos: x.pos, fid: x.id, encrypted, key_fid: if encrypted { f.row.key_fid(x.pos) } else { x.id } });
                    }
                }
                // an encrypted position no field describes
                let described: Vec<u32> = fields.iter().map(|x| x.pos).collect();
                for e in f.enc.iter().filter(|e| !described.contains(&e.pos)) {
                    fields.push(MovedField { pos: e.pos, fid: 0, encrypted: true, key_fid: e.key_fid });
                }
                fields.sort_by_key(|x| x.pos);
                MovedFileRec { id: f.row.id.clone(), v1_name: self.old_name(&f.name), v1_ks: f.old_ks, ks: f.new_ks, fields }
            })
            .collect();
        MoveRecord { v1_names: self.keys.names().to_vec(), audit_last_v1: self.audit_entries, files, held: self.keys.held().to_vec() }
    }

    /// Where one row of the old file goes.
    pub fn route(&self, row: RawRow) -> Routed {
        let k = row.ks;
        if k & 0x8000_0000 != 0 {
            return self.route_index(row);
        }
        let put = |ks: Keyspace, key: Vec<u8>, value: Vec<u8>| -> Routed {
            match store::ks::check_put(ks, &key, &value) {
                Ok(()) => Routed::Put(RawRow { ks, key, value }),
                Err(why) => Routed::Quarantine(quarantine_row(k, &row.key, &row.value, &why)),
            }
        };
        let quarantine = |why: &str| Routed::Quarantine(quarantine_row(k, &row.key, &row.value, why));
        match k {
            legacy::V1_CATALOG | legacy::V1_DEFS => Routed::Consumed,
            V1_SEQUENCES => match row.key.strip_prefix(b"id:").and_then(|d| std::str::from_utf8(d).ok()).and_then(|d| d.parse::<Keyspace>().ok()) {
                Some(n) if self.by_old.contains_key(&n) => {
                    if row.value.len() == 8 {
                        Routed::Consumed
                    } else {
                        quarantine("a sequence counter that is not 8 bytes")
                    }
                }
                _ => put(ks::SEQUENCES, row.key.clone(), row.value.clone()),
            },
            // the lock-out is kept in SIGNIN_STATE, off the user's record
            V1_USERS => put(ks::USERS, row.key.clone(), strip_locked_until(&row.value)),
            V1_SETTINGS if row.key == b"archive.seq" => {
                if row.value.len() == 8 {
                    put(ks::JOURNAL_STATE, b"state".to_vec(), row.value.clone())
                } else {
                    quarantine("the archive position the data file records is not 8 bytes")
                }
            }
            V1_SETTINGS => {
                let id = (k, row.key.clone());
                if self.settings.handled.contains(&id) {
                    Routed::Consumed
                } else {
                    quarantine(self.settings.why.get(&id).map_or("a key of the settings keyspace that no part of tfmd reads", |s| s.as_str()))
                }
            }
            V1_LISTS => match split_list_key(&row.key) {
                Some((false, owner, name, _)) => {
                    let mut key = owner.to_vec();
                    key.push(0);
                    key.extend_from_slice(&list_name(name));
                    put(ks::LIST_HEADERS, key, self.header_value(&row.value))
                }
                Some((true, owner, name, n)) => {
                    let mut key = owner.to_vec();
                    key.push(0);
                    key.extend_from_slice(&list_name(name));
                    key.push(0);
                    key.extend_from_slice(n);
                    put(ks::LIST_CHUNKS, key, row.value.clone())
                }
                None => quarantine("a key of the saved lists that is neither a header nor a chunk"),
            },
            V1_PROGRAMS if row.key == b"appkey" => quarantine("the app ETag key: format 2 derives it from the master key and the database's id, so the old sealed key is not used (the ETags apps handed out change once)"),
            V1_PROGRAMS => match program_dest(&row.key) {
                // sealed under format-1 keys, or made against the stored bytes of format 1: expired by the move
                Some(ks::BULK_UNDO) => quarantine("the sealed rows of a bulk update's undo: expired by the move (sealed under a format-1 key)"),
                Some(ks::BULK_PLAN_ROWS) => quarantine("the sealed rows of a pending bulk plan: expired by the move (sealed under a format-1 key)"),
                Some(ks::BULK_PLAN_ROWS_EXPIRY) => quarantine("when the rows of a pending bulk plan expire: the rows are expired by the move"),
                Some(ks::BULK_UNDO_META) => match expired_meta(&row.value) {
                    Some(v) => put(ks::BULK_UNDO_META, row.key.clone(), v),
                    None => quarantine("what a bulk update did, which does not read as a record"),
                },
                Some(d) => put(d, row.key.clone(), row.value.clone()),
                None => quarantine("a key of the programs keyspace that no part of tfmd writes"),
            },
            V1_TOKENS if self.system => put(ks::TOKENS, row.key.clone(), row.value.clone()),
            V1_APPROVALS if self.system => put(ks::ACTION_CONFIRMATIONS, row.key.clone(), row.value.clone()),
            V1_AI if self.system => {
                let key = String::from_utf8_lossy(&row.key).into_owned();
                if key.starts_with("provider.") {
                    put(ks::AI_PROVIDERS, row.key.clone(), row.value.clone())
                } else if key.starts_with("standing.") {
                    put(ks::AI_STANDING, row.key.clone(), row.value.clone())
                } else if key.starts_with("usage.") {
                    put(ks::AI_USAGE, row.key.clone(), row.value.clone())
                } else if key == "limits" || key.starts_with("db.") {
                    // the limits are system settings and a database's record is held for it: read once, above
                    let id = (k, row.key.clone());
                    if self.settings.handled.contains(&id) {
                        Routed::Consumed
                    } else {
                        quarantine(self.settings.why.get(&id).map_or("a record of the AI helper's settings that does not read", |s| s.as_str()))
                    }
                } else {
                    quarantine("a record of the AI helper that is of none of its kinds")
                }
            }
            k if k >= legacy::V1_FIRST_USER && !self.system => match self.file_by_old(k) {
                // a file with dates, times or datetimes, encrypted fields or refs by id, or a record id
                // that is not in NFC: the record with its values in the forms of format 2 (its encrypted
                // fields sealed again for its NFC id), and the entries of the indexes that follow them (made again)
                Some(f) if (f.rewrites_values() || nfc_id(&row.key) != row.key) && !row.key.is_empty() => {
                    match f.move_record(&row.key, &row.value, &self.keys, self.state.as_deref()) {
                        Err(m) => Routed::Refused(format!("{} record {}: {}", f.name, String::from_utf8_lossy(&row.key), m)),
                        Ok(mut rows) if rows.len() == 1 => Routed::Put(rows.remove(0)),
                        Ok(rows) => Routed::Many(rows),
                    }
                }
                Some(f) => Routed::Put(RawRow { ks: f.new_ks, key: row.key.clone(), value: row.value.clone() }),
                None => quarantine("a keyspace of records that no file of the catalog is in"),
            },
            _ => quarantine("a keyspace that format 2 does not have"),
        }
    }

    fn route_index(&self, row: RawRow) -> Routed {
        let k = row.ks;
        let quarantine = |why: &str| Routed::Quarantine(quarantine_row(k, &row.key, &row.value, why));
        let Some((fks, fid)) = legacy::v1_split_index_ks(k) else { return quarantine("not an index keyspace") };
        let Some(f) = self.file_by_old(fks) else { return quarantine("an index of a keyspace that no file of the catalog is in") };
        let declared = f.def.as_ref().is_some_and(|d| d.indexes.contains_key(&fid) && d.field_by_id(fid).is_some());
        if !declared {
            return quarantine("an index that no field of its file declares");
        }
        // an index that follows values the move rewrites is made again with the records
        if f.rebuild.contains(&fid) {
            return Routed::Consumed;
        }
        // an entry names its record by id, and the id is written in NFC
        let key = match catalog::decode_index_key(&row.key) {
            Some((value, id)) if nfc_id(&id) != id => txn::index_key(&value, &nfc_id(&id)),
            _ => row.key.clone(),
        };
        Routed::Put(RawRow { ks: catalog::index_ks(f.new_ks, fid), key, value: row.value.clone() })
    }

    /// The format-2 keyspace of the index of field `fid` of the file in old keyspace `old_ks`.
    pub fn new_index_ks(&self, old_ks: Keyspace, fid: u32) -> Option<Keyspace> {
        self.file_by_old(old_ks).map(|f| catalog::index_ks(f.new_ks, fid))
    }
}

/// A position holds one stored field (`catalog.position_used`).  Format 1 allowed no second one,
/// but a definition that holds two keeps the first by field id as stored and turns the other into
/// a computed field over it, marked for review; each is said in `notes`.
fn fix_positions(def: &mut FileDef, notes: &mut Vec<String>) {
    let mut by_pos: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (i, f) in def.fields.iter().enumerate() {
        if f.pos > 0 {
            by_pos.entry(f.pos).or_default().push(i);
        }
    }
    for (pos, mut idx) in by_pos {
        if idx.len() < 2 {
            continue;
        }
        idx.sort_by_key(|i| def.fields[*i].id);
        let first = def.fields[idx[0]].clone();
        for i in idx.into_iter().skip(1) {
            let id = def.fields[i].id;
            let f: &mut FieldDef = &mut def.fields[i];
            notes.push(format!("{}: field {} shared position {} with {}: it is now a computed field over {} (needs review)", def.name, f.name, pos, first.name, first.name));
            f.pos = 0;
            f.computed = Some(Computed { expr: first.name.clone(), stored: false, needs_review: true, error: None, source: None, refs: vec![first.id], heavy: false });
            f.refspec = None;
            if f.ty == FieldType::Ref {
                f.ty = first.ty.clone();
            }
            f.shape = first.shape;
            f.group = None;
            f.required = false;
            f.unique = false;
            f.indexed = false;
            f.checked = false;
            def.indexes.remove(&id);
        }
    }
    def.fields.sort_by_key(|f| (f.pos, f.id));
}

/// A one-line "old -> new" for the dry run: `5 rows -> PROGRAMS 3, TRUST 2`.
pub fn destinations(lay: &Layout, old_ks: Keyspace) -> String {
    let parts: Vec<String> = lay
        .moved
        .iter()
        .filter(|((o, _), _)| *o == old_ks)
        .map(|((_, n), rows)| match n {
            0 => format!("merged into other records ({})", rows),
            n => format!("{} {} row(s)", ks::info_of(*n).map_or("?", |i| i.name), rows),
        })
        .collect();
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use catalog::model::FieldDef;

    #[test]
    fn a_word_is_found_only_as_a_whole_word() {
        assert!(mentions("list customers company", "company"));
        assert!(mentions("x = company;", "company"));
        assert!(!mentions("companyname", "company"));
        assert!(!mentions("a_company", "company"));
        assert!(!mentions("accompany", "company"));
        assert!(mentions("accompany company", "company"));
        assert!(!mentions("", "company"));
    }

    #[test]
    fn list_keys_split_into_owner_name_and_chunk_number() {
        assert_eq!(split_list_key(b"h\0ann\0open.orders"), Some((false, &b"ann"[..], &b"open.orders"[..], &b""[..])));
        assert_eq!(split_list_key(b"c\0ann\0open.orders\0\0\0\0\x07"), Some((true, &b"ann"[..], &b"open.orders"[..], &b"\0\0\0\x07"[..])));
        assert_eq!(split_list_key(b"c\0ann\0open.orders\0\0\0"), None, "a chunk number is 4 bytes");
        assert_eq!(split_list_key(b"x\0ann\0n"), None);
        assert_eq!(list_name(b"a.b.c"), b"a_b_c");
    }

    #[test]
    fn a_second_stored_field_on_a_position_becomes_a_computed_field_over_the_first() {
        let mut d = FileDef::new("F");
        let mut a = FieldDef::new(2, 1, "FIRST", FieldType::Text);
        a.indexed = true;
        let mut b = FieldDef::new(5, 1, "SECOND", FieldType::Integer);
        b.required = true;
        b.indexed = true;
        let c = FieldDef::new(3, 2, "OTHER", FieldType::Text);
        d.fields = vec![a, c, b];
        d.indexes.insert(2, catalog::IndexState::Ready);
        d.indexes.insert(5, catalog::IndexState::Ready);
        let mut notes = Vec::new();
        fix_positions(&mut d, &mut notes);
        assert_eq!(notes.len(), 1, "{:?}", notes);
        assert!(notes[0].contains("SECOND") && notes[0].contains("position 1") && notes[0].contains("FIRST"), "{:?}", notes);
        let stored: Vec<(&str, u32)> = d.fields.iter().filter(|f| f.computed.is_none()).map(|f| (f.name.as_str(), f.pos)).collect();
        assert_eq!(stored, vec![("FIRST", 1), ("OTHER", 2)], "one stored field to a position, the first by field id kept");
        let s = d.field("SECOND").unwrap();
        assert!(s.is_virtual() && s.pos == 0 && !s.required && !s.indexed);
        let c = s.computed.as_ref().unwrap();
        assert_eq!((c.expr.as_str(), c.needs_review, c.refs.clone()), ("FIRST", true, vec![2]));
        assert!(d.indexes.contains_key(&2) && !d.indexes.contains_key(&5));
        // nothing to do when the positions are all different
        let mut n2 = Vec::new();
        fix_positions(&mut d, &mut n2);
        assert!(n2.is_empty());
    }

    #[test]
    fn an_old_index_keyspace_is_taken_apart_and_a_new_one_cannot_collide() {
        let k = legacy::v1_index_ks(18, 3);
        assert_eq!(legacy::v1_split_index_ks(k), Some((18, 3)));
        assert_eq!(legacy::v1_split_index_ks(18), None);
        assert_ne!(catalog::index_ks(34, 3), catalog::index_ks(34, 3 + 2048));
        assert_eq!(legacy::v1_index_ks(18, 3), legacy::v1_index_ks(18, 3 + 2048), "format 1 could not tell them apart");
    }
}
