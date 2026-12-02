// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The manifest of a backup, `backup/1` (backup design 1, key-rotation design 2): JSON, written last, with a MAC
//! over every other member under a key derived from the database key (keyed BLAKE2b).  The form is frozen once
//! backups exist: a later build reads every `backup/N` it ever wrote.  A reader keeps members it does not know (the
//! MAC covers them), and `erasure_ledger: {count, head}` is a member that is absent until privacy exists.

use crypto::SecretKey;
use text::json::{self, Json};

/// The value of the `tfmd` member (a historical identifier - the project was "tfmd"; kept: it is inside every existing backup).
pub const FORMAT: &str = "backup/1";

/// One file of a backup folder: its size and SHA-256 (hex), as read back from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub db: String,
    pub db_id: String,
    pub stamp: String,
    pub created_ms: u64,
    pub tfmd_version: String,
    pub data_format: u32,
    pub archive_magic: String,
    /// The SQLCipher settings the files are opened with (page size, KDF, cipher, HMAC).
    pub cipher: Vec<(String, String)>,
    /// The archive's last frame at the pin, and the chain hash (hex) at it.
    pub position: u64,
    pub chain_hash: String,
    /// The position the data file states for itself (`JOURNAL_STATE`): it is the pinned one.
    pub state_position: u64,
    /// The segment: the frame it starts after, the hash it starts from, and how many frames it holds.
    pub segment_base: u64,
    pub segment_base_hash: String,
    pub segment_frames: u64,
    /// The line (backup design 3): 0 when the database is made, raised by every swap.
    pub line: u64,
    pub parent_line: Option<u64>,
    pub fork_position: Option<u64>,
    pub audit_count: u64,
    pub audit_head: String,
    pub records: u64,
    /// Short keyed check values of the master key and of the database key (never the keys).
    pub master_id: String,
    pub db_key_id: String,
    pub master_gen: u32,
    pub db_key_gen: u32,
    pub field_root_gen: u32,
    /// `full` (an incremental backup would use another kind and name its `base`).
    pub kind: String,
    pub base: String,
    /// `sealed` or `open` (an open backup also holds the database key in clear, in `KEY`).
    pub security: String,
    pub files: Vec<FileEntry>,
    /// Reserved (backup design 4a): the erasure ledger's count and head at the time; absent until privacy exists.
    pub erasure_ledger: Option<(u64, String)>,
    /// The recovery lock (`recovery-k2-names.md` K11): `{kit_id, kit_no, lock}`, the lock the base64url of its 134 bytes; the MAC covers it.
    /// Absent from a backup made before the installation had a recovery kit (an open backup of an installation with none).
    pub recovery: Option<crate::recovery::Member>,
    /// Members this build does not know, kept as read so the MAC still covers them.
    pub extra: Vec<(String, Json)>,
}

fn n(v: u64) -> Json {
    Json::Num(v.to_string())
}
fn s(v: &str) -> Json {
    Json::Str(v.to_string())
}
fn opt(v: Option<u64>) -> Json {
    v.map_or(Json::Null, n)
}

/// The key a manifest's MAC is made under: derived from the database key, so only whoever can open the database's
/// files can make or check it (an open backup carries that key: its MAC is then an integrity check only).
pub fn mac_key(db_key: &SecretKey) -> SecretKey {
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    SecretKey::from_bytes(&crypto::keyed_hash(db_key, b"tfmd backup manifest mac key v1"))
}

/// The short keyed check value that names a key without revealing it.
pub fn key_id(key: &SecretKey, label: &str) -> String {
    crypto::to_hex(&crypto::keyed_hash(key, label.as_bytes())[..8])
}

impl Manifest {
    /// The number `needs kit N` names (`recovery-k2-names.md` K21): the recovery kit's number when the backup carries a lock, else the
    /// master key's generation (a backup made before locks).
    pub fn kit_number(&self) -> u32 {
        self.recovery.as_ref().map_or(self.master_gen, |r| r.kit_no)
    }

    /// Every member but the MAC, in the one fixed order.
    pub fn members(&self) -> Vec<(String, Json)> {
        let cipher = Json::Obj(self.cipher.iter().map(|(k, v)| (k.clone(), s(v))).collect());
        let files = Json::Obj(self.files.iter().map(|f| (f.name.clone(), Json::Obj(vec![("size".into(), n(f.size)), ("sha256".into(), s(&f.sha256))]))).collect());
        // historical identifier (the project was "tfmd"); kept: the manifest's `tfmd` and `tfmd_version` members are inside every existing backup
        let mut m: Vec<(String, Json)> = vec![
            ("tfmd".into(), s(FORMAT)),
            ("db".into(), s(&self.db)),
            ("db_id".into(), s(&self.db_id)),
            ("stamp".into(), s(&self.stamp)),
            ("created_at".into(), s(&super::names::iso(self.created_ms))),
            ("created_ms".into(), n(self.created_ms)),
            ("tfmd_version".into(), s(&self.tfmd_version)),
            ("data_format".into(), n(self.data_format as u64)),
            ("archive_magic".into(), s(&self.archive_magic)),
            ("sqlcipher".into(), cipher),
            ("position".into(), Json::Obj(vec![("archive".into(), n(self.position)), ("chain_hash".into(), s(&self.chain_hash)), ("state".into(), n(self.state_position))])),
            (
                "segment".into(),
                Json::Obj(vec![("base".into(), n(self.segment_base)), ("base_hash".into(), s(&self.segment_base_hash)), ("frames".into(), n(self.segment_frames))]),
            ),
            ("line".into(), Json::Obj(vec![("number".into(), n(self.line)), ("parent".into(), opt(self.parent_line)), ("fork_position".into(), opt(self.fork_position))])),
            ("audit".into(), Json::Obj(vec![("count".into(), n(self.audit_count)), ("head".into(), s(&self.audit_head))])),
            ("records".into(), n(self.records)),
            ("keys".into(), Json::Obj(vec![("master_id".into(), s(&self.master_id)), ("db_key_id".into(), s(&self.db_key_id))])),
            (
                "generations".into(),
                Json::Obj(vec![("master".into(), n(self.master_gen as u64)), ("db_key".into(), n(self.db_key_gen as u64)), ("field_root".into(), n(self.field_root_gen as u64))]),
            ),
            ("kind".into(), s(&self.kind)),
            ("base".into(), s(&self.base)),
            ("security".into(), s(&self.security)),
            ("files".into(), files),
        ];
        if let Some((count, head)) = &self.erasure_ledger {
            m.push(("erasure_ledger".into(), Json::Obj(vec![("count".into(), n(*count)), ("head".into(), s(head))])));
        }
        if let Some(r) = &self.recovery {
            m.push(("recovery".into(), Json::Obj(vec![("kit_id".into(), s(&r.kit_id)), ("kit_no".into(), n(r.kit_no as u64)), ("lock".into(), s(&text::encode::base64url_encode(&r.lock)))])));
        }
        m.extend(self.extra.iter().cloned());
        m
    }

    /// The text of the manifest file: every member, then the MAC of them all.
    pub fn encode(&self, db_key: &SecretKey) -> String {
        let mut m = self.members();
        let mac = mac_of(&mac_key(db_key), &m);
        m.push(("mac".into(), Json::Str(mac)));
        let mut t = Json::Obj(m).to_text();
        t.push('\n');
        t
    }
}

/// The MAC (hex) of a manifest's members, in the order given.
pub fn mac_of(key: &SecretKey, members: &[(String, Json)]) -> String {
    crypto::to_hex(&crypto::keyed_hash(key, Json::Obj(members.to_vec()).to_text().as_bytes()))
}

/// A manifest read from a file: what it says, the members the MAC covers, and the MAC it carries.
#[derive(Debug)]
pub struct Read {
    pub manifest: Manifest,
    pub members: Vec<(String, Json)>,
    pub mac: String,
}

impl Read {
    /// True when the MAC of the members holds under the key derived from `db_key`.
    pub fn mac_holds(&self, db_key: &SecretKey) -> bool {
        crypto::ct_eq(mac_of(&mac_key(db_key), &self.members).as_bytes(), self.mac.as_bytes())
    }
}

/// Reads a manifest (the MAC is not checked: it needs the key).  Err says what is wrong with the text.
pub fn parse(text: &str) -> Result<Read, String> {
    let bad = |m: &str| Err(format!("the manifest is not readable: {}", m));
    let Ok(Json::Obj(all)) = json::parse(text.trim_end_matches('\n')) else { return bad("it is not a JSON object") };
    let mac = match all.iter().find(|(k, _)| k == "mac") {
        Some((_, Json::Str(m))) => m.clone(),
        _ => return bad("it has no MAC"),
    };
    let members: Vec<(String, Json)> = all.iter().filter(|(k, _)| k != "mac").cloned().collect();
    let get = |k: &str| members.iter().find(|(n, _)| n == k).map(|(_, v)| v);
    let st = |k: &str| match get(k) {
        Some(Json::Str(v)) => Ok(v.clone()),
        _ => Err(format!("the manifest is not readable: {} is missing or not text", k)),
    };
    let num = |v: Option<&Json>, what: &str| -> Result<u64, String> {
        match v {
            Some(Json::Num(t)) => t.parse::<u64>().map_err(|_| format!("the manifest is not readable: {} is not a whole number", what)),
            _ => Err(format!("the manifest is not readable: {} is missing", what)),
        }
    };
    let sub = |k: &str| -> Result<&Vec<(String, Json)>, String> {
        match get(k) {
            Some(Json::Obj(o)) => Ok(o),
            _ => Err(format!("the manifest is not readable: {} is missing", k)),
        }
    };
    let field = |o: &Vec<(String, Json)>, k: &str| o.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    // historical identifier (the project was "tfmd"); kept: changing it would make existing data unreadable
    let tfmd = st("tfmd")?;
    if tfmd != FORMAT {
        return Err(format!("the manifest is of form {}, which this build does not read", tfmd));
    }
    let position = sub("position")?;
    let segment = sub("segment")?;
    let line = sub("line")?;
    let audit = sub("audit")?;
    let keys = sub("keys")?;
    let gens = sub("generations")?;
    let optn = |o: &Vec<(String, Json)>, k: &str| match field(o, k) {
        Some(Json::Num(t)) => t.parse::<u64>().ok(),
        _ => None,
    };
    let text_of = |o: &Vec<(String, Json)>, k: &str| -> Result<String, String> {
        match field(o, k) {
            Some(Json::Str(v)) => Ok(v),
            _ => Err(format!("the manifest is not readable: {} is missing or not text", k)),
        }
    };
    let cipher = sub("sqlcipher")?.iter().filter_map(|(k, v)| if let Json::Str(t) = v { Some((k.clone(), t.clone())) } else { None }).collect();
    let mut files = Vec::new();
    for (name, v) in sub("files")? {
        let Json::Obj(o) = v else { return bad("a file entry is not an object") };
        files.push(FileEntry { name: name.clone(), size: num(field(o, "size").as_ref(), "a file's size")?, sha256: text_of(o, "sha256")? });
    }
    let erasure_ledger = match get("erasure_ledger") {
        Some(Json::Obj(o)) => Some((num(field(o, "count").as_ref(), "the erasure ledger's count")?, text_of(o, "head")?)),
        _ => None,
    };
    let recovery = match get("recovery") {
        Some(Json::Obj(o)) => {
            let lock = text::encode::base64url_decode(&text_of(o, "lock")?).map_err(|_| "the manifest is not readable: the recovery lock is not base64url".to_string())?;
            Some(crate::recovery::Member { kit_id: text_of(o, "kit_id")?, kit_no: num(field(o, "kit_no").as_ref(), "the recovery kit's number")? as u32, lock })
        }
        _ => None,
    };
    const KNOWN: &[&str] = &[
        "tfmd", "db", "db_id", "stamp", "created_at", "created_ms", "tfmd_version", "data_format", "archive_magic", "sqlcipher", "position", "segment", "line", "audit", "records", "keys", "generations", "kind", "base",
        "security", "files", "erasure_ledger", "recovery",
    ];
    let extra = members.iter().filter(|(k, _)| !KNOWN.contains(&k.as_str())).cloned().collect();
    let manifest = Manifest {
        db: st("db")?,
        db_id: st("db_id")?,
        stamp: st("stamp")?,
        created_ms: num(get("created_ms"), "created_ms")?,
        tfmd_version: st("tfmd_version")?,
        data_format: num(get("data_format"), "data_format")? as u32,
        archive_magic: st("archive_magic")?,
        cipher,
        position: num(field(position, "archive").as_ref(), "the archive position")?,
        chain_hash: text_of(position, "chain_hash")?,
        state_position: num(field(position, "state").as_ref(), "the state position")?,
        segment_base: num(field(segment, "base").as_ref(), "the segment's base")?,
        segment_base_hash: text_of(segment, "base_hash")?,
        segment_frames: num(field(segment, "frames").as_ref(), "the segment's frame count")?,
        line: num(field(line, "number").as_ref(), "the line")?,
        parent_line: optn(line, "parent"),
        fork_position: optn(line, "fork_position"),
        audit_count: num(field(audit, "count").as_ref(), "the audit count")?,
        audit_head: text_of(audit, "head")?,
        records: num(get("records"), "records")?,
        master_id: text_of(keys, "master_id")?,
        db_key_id: text_of(keys, "db_key_id")?,
        master_gen: num(field(gens, "master").as_ref(), "the master generation")? as u32,
        db_key_gen: num(field(gens, "db_key").as_ref(), "the database key generation")? as u32,
        field_root_gen: num(field(gens, "field_root").as_ref(), "the field root generation")? as u32,
        kind: st("kind")?,
        base: st("base")?,
        security: st("security")?,
        files,
        erasure_ledger,
        recovery,
        extra,
    };
    Ok(Read { manifest, members, mac })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Manifest {
        Manifest {
            db: "main".into(),
            db_id: "0123456789abcdef0123456789abcdef".into(),
            stamp: "20251125-033000".into(),
            created_ms: 1_764_041_400_123,
            tfmd_version: "0.1.0".into(),
            data_format: 3,
            archive_magic: "TFMDWAL3".into(),
            cipher: vec![("page_size".into(), "4096".into())],
            position: 12,
            chain_hash: "ab".repeat(32),
            state_position: 12,
            segment_base: 0,
            segment_base_hash: "cd".repeat(32),
            segment_frames: 12,
            line: 0,
            parent_line: None,
            fork_position: None,
            audit_count: 30,
            audit_head: "ef".repeat(32),
            records: 7,
            master_id: "0011223344556677".into(),
            db_key_id: "8899aabbccddeeff".into(),
            master_gen: 1,
            db_key_gen: 1,
            field_root_gen: 1,
            kind: "full".into(),
            base: String::new(),
            security: "sealed".into(),
            files: vec![FileEntry { name: "main.wmv".into(), size: 4096, sha256: "12".repeat(32) }],
            erasure_ledger: None,
            recovery: None,
            extra: Vec::new(),
        }
    }

    #[test]
    fn the_recovery_member_is_written_read_back_and_covered_by_the_mac() {
        let key = SecretKey::generate();
        let lock = crate::recovery::make_lock(&SecretKey::generate(), &crate::recovery::Params { salt: [1; 16], ops: 3, memory: 67_108_864 }, 1, &SecretKey::generate(), 1);
        let mut m = sample();
        m.recovery = crate::recovery::Member::of_lock(&lock);
        assert!(m.recovery.is_some());
        let text = m.encode(&key);
        assert!(text.contains("\"recovery\":{\"kit_id\":\""));
        let r = parse(&text).unwrap();
        assert_eq!(r.manifest.recovery, m.recovery);
        assert!(r.mac_holds(&key));
        // a changed lock is a changed manifest
        let mut other = m.clone();
        other.recovery.as_mut().unwrap().kit_no = 2;
        let forged = text.replace(&text::encode::base64url_encode(&lock), &text::encode::base64url_encode(&other.recovery.as_ref().unwrap().lock)).replace("\"kit_no\":1", "\"kit_no\":2");
        assert!(!parse(&forged).unwrap().mac_holds(&key));
        // a manifest of the older form (no member) still reads
        assert_eq!(parse(&sample().encode(&key)).unwrap().manifest.recovery, None);
    }

    #[test]
    fn a_manifest_reads_back_and_its_mac_holds_only_under_its_key() {
        let key = SecretKey::generate();
        let m = sample();
        let text = m.encode(&key);
        let r = parse(&text).unwrap();
        assert_eq!(r.manifest, m);
        assert!(r.mac_holds(&key));
        assert!(!r.mac_holds(&SecretKey::generate()));
        // any change of any member is caught
        let tampered = text.replace("\"records\":7", "\"records\":8");
        assert!(!parse(&tampered).unwrap().mac_holds(&key));
    }

    #[test]
    fn the_reserved_erasure_ledger_and_unknown_members_are_accepted_and_covered() {
        let key = SecretKey::generate();
        let mut m = sample();
        m.erasure_ledger = Some((3, "ff".repeat(32)));
        m.extra = vec![("later".into(), Json::Str("x".into()))];
        let r = parse(&m.encode(&key)).unwrap();
        assert_eq!(r.manifest.erasure_ledger, Some((3, "ff".repeat(32))));
        assert_eq!(r.manifest.extra.len(), 1);
        assert!(r.mac_holds(&key));
    }

    #[test]
    fn another_form_is_not_read_as_this_one() {
        let key = SecretKey::generate();
        let t = sample().encode(&key).replace("backup/1", "backup/2");
        assert!(parse(&t).unwrap_err().contains("backup/2"));
    }
}
