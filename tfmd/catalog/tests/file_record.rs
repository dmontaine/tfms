// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `file/1` (storage step S2): one typed record per file in the `FILES` keyspace; files start at
//! the first user keyspace; a position is never given twice; an index keyspace holds a field id of
//! 16 bits.

use catalog::filerec;
use catalog::{Catalog, IndexState};
use crypto::SecretKey;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use store::Reader;
use text::json;

static N: AtomicU32 = AtomicU32::new(0);

struct Env {
    dir: PathBuf,
    db: db::Database,
    cat: Arc<Catalog>,
}

impl Env {
    fn new() -> Env {
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = PathBuf::from(format!("/tmp/tfmd-filerec-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = db::Database::create(&dir.join("t"), &SecretKey::generate()).unwrap();
        let cat = db.catalog().clone();
        Env { dir, db, cat }
    }

    fn ok(&self, j: &str) {
        let v = json::parse(j).unwrap();
        self.cat.apply("tester", "local", &v).unwrap_or_else(|e| panic!("{} failed: {}", j, e));
    }

    fn err(&self, j: &str) -> String {
        let v = json::parse(j).unwrap();
        match self.cat.apply("tester", "local", &v) {
            Ok(_) => panic!("{} should have been refused", j),
            Err(e) => e.to_string(),
        }
    }

    fn pos(&self, file: &str, field: &str) -> u32 {
        self.cat.state().files[file].def.as_ref().unwrap().field(field).unwrap().pos
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn files_start_at_the_first_user_keyspace_and_a_position_is_never_given_twice() {
    let e = Env::new();
    e.ok(r#"{"op":"create_file","file":"A"}"#);
    e.ok(r#"{"op":"create_file","file":"B"}"#);
    let st = e.cat.state();
    assert_eq!((st.files["A"].row.ks, st.files["B"].row.ks), (store::ks::FIRST_USER, store::ks::FIRST_USER + 1));
    // each file has an id of its own (128 random bits, 32 hex digits), whatever its number
    let (ia, ib) = (&st.files["A"].row.id, &st.files["B"].row.id);
    assert!(ia.len() == 32 && ib.len() == 32 && ia != ib && ia.bytes().all(|b| b.is_ascii_hexdigit()), "{} {}", ia, ib);
    // A field is defined by its name: it is given the next position.
    e.ok(r#"{"op":"define_field","file":"A","name":"ONE","type":"text"}"#);
    e.ok(r#"{"op":"define_field","file":"A","name":"TWO","type":"text"}"#);
    assert_eq!((e.pos("A", "ONE"), e.pos("A", "TWO")), (1, 2));
    // Dropping the last field does not free its position: its data would reappear in the next field.
    e.ok(r#"{"op":"drop_field","file":"A","name":"TWO"}"#);
    e.ok(r#"{"op":"define_field","file":"A","name":"THREE","type":"text"}"#);
    assert_eq!(e.pos("A", "THREE"), 3);
    // A position that was named is past too; and the record says so.
    e.ok(r#"{"op":"define_field","file":"A","name":"TEN","pos":10,"type":"text"}"#);
    e.ok(r#"{"op":"define_field","file":"A","name":"NEXT","type":"text"}"#);
    assert_eq!(e.pos("A", "NEXT"), 11);
    let text = String::from_utf8(e.db.store().get(store::ks::FILES, b"A").unwrap().unwrap()).unwrap();
    assert!(text.contains("\"next_pos\":12") && text.contains("\"next_field_id\":6"), "{}", text);
    // A position that held a field that was dropped is never given again, named or not: what was left there
    // (a sealed value too) would show in the new field.
    e.ok(r#"{"op":"define_field","file":"A","name":"TEMP","pos":20,"type":"text"}"#);
    e.ok(r#"{"op":"drop_field","file":"A","name":"TEMP"}"#);
    let m = e.err(r#"{"op":"define_field","file":"A","name":"LATER","pos":20,"type":"text"}"#);
    assert!(m.contains("position 20") && m.contains("dropped") && m.contains("never given twice"), "{}", m);
    e.ok(r#"{"op":"define_field","file":"A","name":"AUTO","type":"text"}"#);
    assert_eq!(e.pos("A", "AUTO"), 21, "and the next one given is past it");
    e.ok(r#"{"op":"drop_field","file":"A","name":"AUTO"}"#);
    let text = String::from_utf8(e.db.store().get(store::ks::FILES, b"A").unwrap().unwrap()).unwrap();
    assert!(text.contains("\"next_pos\":22") && text.contains("\"next_field_id\":8") && text.contains("\"dropped_pos\":[2,20,21]"), "{}", text);
    // A stored field has one position and one name; a second one is refused naming the first.
    let m = e.err(r#"{"op":"define_field","file":"A","name":"CLASH","pos":1,"type":"text"}"#);
    assert!(m.contains("position 1") && m.contains("ONE"), "{}", m);
    // Field ids are never reused either.
    let st = e.cat.state();
    let ids: Vec<u32> = st.files["A"].def.as_ref().unwrap().fields.iter().map(|f| f.id).collect();
    assert_eq!(ids, vec![1, 3, 4, 5]);
}

#[test]
fn a_file_record_reads_back_as_the_file_it_describes() {
    let e = Env::new();
    e.ok(r#"{"op":"create_file","file":"CUSTOMERS","description":"people who buy"}"#);
    e.ok(r#"{"op":"define_field","file":"CUSTOMERS","name":"NAME","type":"text","ci":true,"required":true,"heading":"Name","description":"the name"}"#);
    e.ok(r#"{"op":"define_field","file":"CUSTOMERS","name":"TAXID","type":"text","encrypted":true}"#);
    e.ok(r#"{"op":"create_file","file":"ORDERS","description":"what they bought"}"#);
    e.ok(r#"{"op":"define_field","file":"ORDERS","name":"CUSTOMER","type":"ref","ref":{"file":"CUSTOMERS","reverse":"ORDERS_PLACED"}}"#);
    e.ok(r#"{"op":"define_field","file":"ORDERS","name":"PRODUCT","type":"text","shape":"multi","group":"LINES"}"#);
    e.ok(r#"{"op":"define_field","file":"ORDERS","name":"QTY","type":"integer","shape":"multi","group":"LINES","indexed":true}"#);
    e.ok(r#"{"op":"define_field","file":"ORDERS","name":"STATUS","type":"text","allowed":["OPEN","PAID"],"indexed":true}"#);
    e.ok(r#"{"op":"define_field","file":"ORDERS","name":"AMOUNT","type":"number(2)"}"#);
    e.ok(r#"{"op":"define_field","file":"ORDERS","name":"DOUBLE","type":"number(2)","computed":{"expr":"AMOUNT * 2","mode":"virtual"}}"#);
    e.ok(r#"{"op":"set_checked","file":"ORDERS","field":"STATUS","checked":true}"#);
    e.ok(r#"{"op":"set_sensitive","file":"ORDERS","sensitive":true}"#);
    let st = e.cat.state();
    for name in ["CUSTOMERS", "ORDERS"] {
        let stored = e.db.store().get(store::ks::FILES, name.as_bytes()).unwrap().unwrap();
        let (row, def) = filerec::decode(name.as_bytes(), &stored).expect("a file/1 record");
        assert_eq!(row, st.files[name].row, "{}", name);
        assert_eq!(def, st.files[name].def, "{}", name);
        // What was read writes back to the same bytes.
        assert_eq!(filerec::encode(&row, def.as_ref()).into_bytes(), stored, "{}", name);
    }
    let orders = st.files["ORDERS"].def.as_ref().unwrap();
    assert_eq!(orders.groups.len(), 1);
    assert_eq!(orders.group_members("LINES").len(), 2);
    assert!(orders.field("DOUBLE").unwrap().is_virtual());
    assert_eq!(orders.indexes.get(&orders.field("STATUS").unwrap().id), Some(&IndexState::Ready));
    assert!(st.files["ORDERS"].row.sensitive);
    assert_eq!(st.files["CUSTOMERS"].row.encrypted, vec![2]);
    // The groups are lists of field ids, the computed fields their own array.
    let text = String::from_utf8(e.db.store().get(store::ks::FILES, b"ORDERS").unwrap().unwrap()).unwrap();
    assert!(text.contains("\"groups\":[{\"name\":\"LINES\",\"fields\":[2,3]}]"), "{}", text);
    assert!(text.contains("\"computed\":[{\"fid\":6,\"name\":\"DOUBLE\""), "{}", text);
    assert!(text.contains("\"target\":\"CUSTOMERS\",\"reverse\":\"ORDERS_PLACED\""), "{}", text);
    // A record of another kind, or of another name, is not a file.
    assert!(filerec::decode(b"ORDERS", b"16\x1d0\x1d0\x1d0\x1d").is_none());
    assert!(filerec::decode(b"OTHER", &e.db.store().get(store::ks::FILES, b"ORDERS").unwrap().unwrap()).is_none());
    // The catalog loads again from the store as it was.
    let again = catalog::State::load(e.db.store().as_ref()).unwrap();
    assert_eq!(again.files["ORDERS"].def, st.files["ORDERS"].def);
    assert_eq!(again.files_digest, st.files_digest);
}

#[test]
fn an_index_keyspace_holds_a_field_id_of_sixteen_bits() {
    use catalog::state::{MAX_FIELD_ID, MAX_FILE_KS};
    // Format 1 kept 11 bits: field 1 and field 2049 shared an index keyspace.
    assert_ne!(catalog::index_ks(32, 1), catalog::index_ks(32, 2049));
    assert_ne!(catalog::index_ks(32, 1), catalog::index_ks(33, 1));
    assert_eq!(MAX_FIELD_ID, 65535);
    assert!(catalog::index_ks(MAX_FILE_KS, MAX_FIELD_ID) >= 0x8000_0000, "an index is always above every file");
    assert_ne!(catalog::index_ks(MAX_FILE_KS, MAX_FIELD_ID), catalog::index_ks(MAX_FILE_KS - 1, MAX_FIELD_ID));
    // Every index keyspace of the first files and fields is distinct.
    let mut seen = std::collections::HashSet::new();
    for f in 32..40 {
        for id in [1, 2, 2047, 2048, 2049, 4095, 65535] {
            assert!(seen.insert(catalog::index_ks(f, id)), "{} {}", f, id);
        }
    }
}

#[test]
fn a_record_of_another_kind_cannot_be_written_into_the_files_keyspace() {
    let e = Env::new();
    let mut s = e.db.session();
    let m = s.write(store::ks::FILES, b"old", b"32\x1d0\x1d0\x1d0\x1d").unwrap_err().to_string();
    assert!(m.contains("FILES") && m.contains("one kind of record"), "{}", m);
    // Aliases are gone from the operations.
    let m = e.err(r#"{"op":"alias","file":"X","field":"Y","name":"Z"}"#);
    assert!(m.contains("aliases were removed"), "{}", m);
}
