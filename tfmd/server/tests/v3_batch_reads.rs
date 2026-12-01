// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Interface step V3, part 2: the batch envelope (and `/transaction` refused naming it), `records/get`, `?fields=`, a file's
//! description and `where` on the records list.

mod common;

use auth::jx::Get;
use auth::Level;
use common::*;
use text::json::Json;

const DB: &str = "/api/v1/dbs/main";

fn setup() -> (Env, Client) {
    let env = Env::new();
    let d = env.token_client("dev1", Level::Developer);
    make_described(&d, "people", &[("NAME", "text"), ("CITY", "text"), ("AGE", "integer")]);
    for (id, name, city, age) in [("p1", "Ann", "Oslo", "30"), ("p2", "Bob", "Rome", "41"), ("p3", "Cy", "Oslo", "52")] {
        let r = d.put(&format!("{}/files/people/records/{}", DB, id), &[("If-None-Match", "*")], &recn(&[("NAME", name), ("CITY", city), ("AGE", age)]));
        assert_eq!(r.status, 201, "{}", r.text());
    }
    (env, d)
}

fn etag(d: &Client, id: &str) -> String {
    d.get(&format!("{}/files/people/records/{}", DB, id)).header("etag").unwrap().to_string()
}

#[test]
fn a_batch_creates_changes_and_deletes_in_one_commit_with_a_status_and_body_each() {
    let (_env, d) = setup();
    let (e1, e2) = (etag(&d, "p1"), etag(&d, "p2"));
    let body = format!(
        "{{\"items\":[{{\"op\":\"put\",\"file\":\"people\",\"id\":\"p4\",\"fields\":{{\"NAME\":\"Di\"}}}},{{\"op\":\"patch\",\"file\":\"people\",\"id\":\"p1\",\"fields\":{{\"CITY\":\"Bergen\"}},\"if_match\":{}}},{{\"op\":\"delete\",\"file\":\"people\",\"id\":\"p2\",\"if_match\":{}}}]}}",
        text::json::Json::Str(e1).to_text(),
        text::json::Json::Str(e2).to_text()
    );
    let r = d.post(&format!("{}/batch", DB), &body);
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let results = j.arr("results").unwrap();
    assert_eq!(results.iter().map(|x| x.num("status").unwrap()).collect::<Vec<_>>(), vec![201, 200, 204]);
    assert!(results.iter().all(|x| x.get("ok") == Some(&Json::Bool(true))));
    assert_eq!(results[1].get("body").unwrap().get("fields").unwrap().str("NAME"), Some("Ann"), "a patch leaves the other fields");
    assert_eq!(results[1].get("body").unwrap().get("fields").unwrap().str("CITY"), Some("Bergen"));
    assert_eq!(d.get(&format!("{}/files/people/records/p2", DB)).status, 404);
    assert_eq!(d.get(&format!("{}/files/people/records/p4", DB)).status, 200);
}

#[test]
fn an_atomic_batch_that_fails_applies_nothing_and_points_at_the_failing_item() {
    let (_env, d) = setup();
    let body = "{\"items\":[{\"op\":\"put\",\"file\":\"people\",\"id\":\"n1\",\"fields\":{\"NAME\":\"N\"}},{\"op\":\"patch\",\"file\":\"people\",\"id\":\"p1\",\"fields\":{\"CITY\":\"X\"},\"if_match\":\"\\\"stale\\\"\"},{\"op\":\"put\",\"file\":\"people\",\"id\":\"n2\",\"fields\":{\"NAME\":\"N\"}}]}";
    let r = d.post(&format!("{}/batch", DB), body);
    assert_eq!((r.status, r.code()), (412, "record.conflict".to_string()), "{}", r.text());
    assert_eq!(r.json().str("pointer"), Some("/items/1"));
    assert_eq!(d.get(&format!("{}/files/people/records/n1", DB)).status, 404, "an earlier item was applied");
    assert_eq!(d.get(&format!("{}/files/people/records/n2", DB)).status, 404);
    // a put with no if_match creates: on a record that exists it is refused
    let dup = "{\"items\":[{\"op\":\"put\",\"file\":\"people\",\"id\":\"p1\",\"fields\":{\"NAME\":\"Z\"}}]}";
    let r = d.post(&format!("{}/batch", DB), dup);
    assert_eq!((r.status, r.code()), (412, "record.duplicate".to_string()), "{}", r.text());
    assert_eq!(r.json().str("pointer"), Some("/items/0"));
}

#[test]
fn a_batch_that_is_not_atomic_is_always_200_with_a_result_per_item() {
    let (_env, d) = setup();
    let body = "{\"atomic\":false,\"items\":[{\"op\":\"put\",\"file\":\"people\",\"id\":\"m1\",\"fields\":{\"NAME\":\"M\"}},{\"op\":\"patch\",\"file\":\"people\",\"id\":\"p1\",\"fields\":{\"CITY\":\"X\"},\"if_match\":\"\\\"stale\\\"\"},{\"op\":\"put\",\"file\":\"nowhere\",\"id\":\"q\",\"fields\":{}},{\"op\":\"put\",\"file\":\"people\",\"id\":\"m2\",\"fields\":{\"NAME\":\"M2\"}}]}";
    let r = d.post(&format!("{}/batch", DB), body);
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let results = j.arr("results").unwrap();
    assert_eq!(results.len(), 4);
    assert_eq!(results.iter().map(|x| x.get("ok") == Some(&Json::Bool(true))).collect::<Vec<_>>(), vec![true, false, false, true]);
    assert_eq!(results[1].num("status"), Some(412));
    assert_eq!(results[1].get("problem").unwrap().str("code"), Some("record.conflict"));
    assert_eq!(results[1].get("problem").unwrap().str("pointer"), Some("/items/1"));
    assert_eq!(results[2].get("problem").unwrap().str("code"), Some("file.not_found"));
    assert_eq!(d.get(&format!("{}/files/people/records/m1", DB)).status, 200, "the items that could be applied were");
    assert_eq!(d.get(&format!("{}/files/people/records/m2", DB)).status, 200);
}

#[test]
fn a_batch_checks_each_items_scope_and_the_old_forms_are_refused_naming_the_new_one() {
    let (env, d) = setup();
    let ro = env.token_client_scoped("dev2", "main", Level::Developer, &["read".to_string()]);
    let r = ro.post(&format!("{}/batch", DB), "{\"items\":[{\"op\":\"put\",\"file\":\"people\",\"id\":\"s1\",\"fields\":{\"NAME\":\"S\"}}]}");
    assert_denied(&r, "scope", "a read token writing in a batch");
    assert_eq!(r.json().str("pointer"), Some("/items/0"));
    let r = d.post(&format!("{}/transaction", DB), "{\"ops\":[]}");
    assert_eq!((r.status, r.code()), (404, "route.retired".to_string()), "{}", r.text());
    assert!(r.text().contains("batch"), "{}", r.text());
    let r = d.post(&format!("{}/batch", DB), "{\"ops\":[]}");
    assert_eq!(r.status, 400);
    assert!(r.text().contains("items"), "{}", r.text());
    assert_eq!(d.post(&format!("{}/batch", DB), "{\"items\":[]}").status, 400);
}

#[test]
fn several_records_by_id_come_back_with_the_missing_ones_named_and_a_read_token_is_enough() {
    let (env, _d) = setup();
    let ro = env.token_client_scoped("dev2", "main", Level::Developer, &["read".to_string()]);
    let r = ro.post(&format!("{}/files/people/records/get", DB), "{\"ids\":[\"p3\",\"p1\",\"zz\"]}");
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let ids: Vec<&str> = j.arr("items").unwrap().iter().map(|x| x.str("id").unwrap()).collect();
    assert_eq!(ids, vec!["p3", "p1"]);
    assert_eq!(j.get("missing"), Some(&auth::jx::arr_s(["zz"])));
    let r = ro.post(&format!("{}/files/people/records/get", DB), "{\"ids\":[\"p1\"],\"fields\":[\"CITY\"]}");
    let item = &r.json().arr("items").unwrap()[0].clone();
    assert_eq!(item.get("fields").unwrap().str("CITY"), Some("Oslo"));
    assert!(item.get("fields").unwrap().get("NAME").is_none());
    assert_eq!(ro.post(&format!("{}/files/people/records/get", DB), "{\"ids\":[]}").status, 400);
    assert_eq!(ro.post(&format!("{}/files/people/records/get", DB), "{\"ids\":[\"p1\"],\"fields\":[\"NOPE\"]}").code(), "field.unknown");
    // a record whose id is "get" is still a record
}

#[test]
fn a_partial_record_has_the_whole_records_etag_and_an_unknown_field_is_refused() {
    let (_env, d) = setup();
    let whole = d.get(&format!("{}/files/people/records/p1", DB));
    let part = d.get(&format!("{}/files/people/records/p1?fields=CITY", DB));
    assert_eq!(part.status, 200, "{}", part.text());
    assert_eq!(part.header("etag"), whole.header("etag"));
    assert_eq!(part.json().str("etag"), whole.json().str("etag"));
    let f = part.json().get("fields").unwrap().clone();
    assert_eq!(f.str("CITY"), Some("Oslo"));
    assert!(f.get("NAME").is_none());
    let bad = d.get(&format!("{}/files/people/records/p1?fields=CITY,NOPE", DB));
    assert_eq!((bad.status, bad.code()), (422, "field.unknown".to_string()), "{}", bad.text());
    let list = d.get(&format!("{}/files/people/records?fields=NAME", DB)).json();
    assert!(list.arr("items").unwrap().iter().all(|x| x.get("fields").unwrap().get("CITY").is_none() && x.get("fields").unwrap().str("NAME").is_some()));
}

#[test]
fn a_files_description_names_its_fields_and_types() {
    let (_env, d) = setup();
    let r = d.get(&format!("{}/files/people", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert_eq!(j.str("name"), Some("people"));
    let fields: Vec<(String, String)> = j.arr("fields").unwrap().iter().map(|f| (f.str("name").unwrap().to_string(), f.str("type").unwrap().to_string())).collect();
    assert_eq!(fields[0].0, "NAME");
    assert!(fields.iter().any(|(n, t)| n == "AGE" && t.contains("integer")), "{:?}", fields);
    assert_eq!(j.get("sensitive"), Some(&Json::Bool(false)));
    assert_eq!(j.get("encrypted"), Some(&auth::jx::arr_s(Vec::<&str>::new())));
    assert_eq!(d.get(&format!("{}/files/nothing", DB)).status, 404);
}

#[test]
fn where_on_the_records_list_narrows_it_and_a_malformed_one_is_a_query_problem() {
    let (_env, d) = setup();
    let r = d.get(&format!("{}/files/people/records?where=CITY%20%3D%20%22Oslo%22", DB));
    assert_eq!(r.status, 200, "{}", r.text());
    let ids: Vec<String> = r.json().arr("items").unwrap().iter().map(|x| x.str("id").unwrap().to_string()).collect();
    assert_eq!(ids, vec!["p1", "p3"]);
    // it pages like the list does
    let r = d.get(&format!("{}/files/people/records?where=CITY%20%3D%20%22Oslo%22&page_size=1", DB)).json();
    assert_eq!(r.arr("items").unwrap().len(), 1);
    assert!(r.str("next").is_some());
    let bad = d.get(&format!("{}/files/people/records?where=CITY%20%3D%3D%20%3D", DB));
    assert_eq!(bad.status / 100, 4, "{}", bad.text());
    assert!(bad.code().starts_with("query."), "{}", bad.text());
}
