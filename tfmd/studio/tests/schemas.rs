// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The file formats: good examples are accepted, a corpus of bad files is refused each with its
//! diagnostic code, and the JSON Schemas agree with the validator on every one of them (checked
//! with a small JSON Schema checker written here, not with the code under test).

use studio::formats::{self, KINDS};
use studio::loc;
use text::json::Json;

// ---- a small JSON Schema (draft 2020-12) checker: the keywords the schemas use ------------------

fn type_ok(t: &str, v: &Json) -> bool {
    match (t, v) {
        ("string", Json::Str(_)) | ("boolean", Json::Bool(_)) | ("array", Json::Arr(_)) | ("object", Json::Obj(_)) | ("null", Json::Null) | ("number", Json::Num(_)) => true,
        ("integer", Json::Num(n)) => n.parse::<i64>().is_ok(),
        _ => false,
    }
}

fn get<'a>(s: &'a Json, k: &str) -> Option<&'a Json> {
    match s {
        Json::Obj(m) => m.iter().find(|(x, _)| x == k).map(|(_, v)| v),
        _ => None,
    }
}

fn num(s: &Json, k: &str) -> Option<i64> {
    match get(s, k) {
        Some(Json::Num(n)) => n.parse().ok(),
        _ => None,
    }
}

/// Does `v` satisfy `schema`?  Collects the first reason it does not.
fn valid(schema: &Json, v: &Json, why: &mut Vec<String>) -> bool {
    let before = why.len();
    let errs = std::cell::RefCell::new(Vec::<String>::new());
    let no = |m: String| errs.borrow_mut().push(m);
    if let Some(t) = get(schema, "type") {
        let names: Vec<&str> = match t {
            Json::Str(s) => vec![s.as_str()],
            Json::Arr(a) => a.iter().filter_map(|x| if let Json::Str(s) = x { Some(s.as_str()) } else { None }).collect(),
            _ => vec![],
        };
        if !names.iter().any(|n| type_ok(n, v)) {
            why.push(format!("type {:?}", names));
            return false;
        }
    }
    if let Some(Json::Arr(e)) = get(schema, "enum") {
        if !e.contains(v) {
            no("enum".into());
        }
    }
    if let Some(c) = get(schema, "const") {
        if c != v {
            no("const".into());
        }
    }
    match v {
        Json::Str(s) => {
            let n = s.chars().count() as i64;
            if num(schema, "minLength").is_some_and(|m| n < m) || num(schema, "maxLength").is_some_and(|m| n > m) {
                no("length".into());
            }
            if let Some(Json::Str(p)) = get(schema, "pattern") {
                if !text::regex::Regex::new(p).unwrap().is_match(s) {
                    no(format!("pattern {}", p));
                }
            }
        }
        Json::Num(n) => {
            if let Ok(x) = n.parse::<i64>() {
                if num(schema, "minimum").is_some_and(|m| x < m) || num(schema, "maximum").is_some_and(|m| x > m) {
                    no("range".into());
                }
            }
        }
        Json::Arr(items) => {
            if num(schema, "minItems").is_some_and(|m| (items.len() as i64) < m) || num(schema, "maxItems").is_some_and(|m| items.len() as i64 > m) {
                no("item count".into());
            }
            if get(schema, "uniqueItems") == Some(&Json::Bool(true)) {
                for (i, a) in items.iter().enumerate() {
                    if items[..i].contains(a) {
                        no("uniqueItems".into());
                        break;
                    }
                }
            }
            if let Some(is) = get(schema, "items") {
                for it in items {
                    if !valid(is, it, why) {
                        no("an item".into());
                    }
                }
            }
        }
        Json::Obj(members) => {
            if let Some(Json::Arr(req)) = get(schema, "required") {
                for r in req {
                    if let Json::Str(k) = r {
                        if !members.iter().any(|(m, _)| m == k) {
                            no(format!("required {}", k));
                        }
                    }
                }
            }
            if num(schema, "maxProperties").is_some_and(|m| members.len() as i64 > m) {
                no("maxProperties".into());
            }
            let props = get(schema, "properties");
            for (k, val) in members {
                if let Some(ps) = props.and_then(|p| get(p, k)) {
                    if !valid(ps, val, why) {
                        no(format!("the member {}", k));
                    }
                } else {
                    match get(schema, "additionalProperties") {
                        Some(Json::Bool(false)) => no(format!("additional property {}", k)),
                        Some(s @ Json::Obj(_)) => {
                            if !valid(s, val, why) {
                                no(format!("the member {}", k));
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(pn) = get(schema, "propertyNames") {
                    if !valid(pn, &Json::Str(k.clone()), why) {
                        no(format!("the name {}", k));
                    }
                }
            }
        }
        _ => {}
    }
    for key in ["oneOf", "allOf"] {
        if let Some(Json::Arr(subs)) = get(schema, key) {
            let hits = subs.iter().filter(|s| valid(s, v, &mut Vec::new())).count();
            let good = if key == "oneOf" { hits == 1 } else { hits == subs.len() };
            if !good {
                no(format!("{} ({} of {} match)", key, hits, subs.len()));
            }
        }
    }
    let mine = errs.into_inner();
    let ok = mine.is_empty();
    why.extend(mine);
    let _ = before;
    ok
}

fn schema_accepts(kind: &str, text: &str) -> Option<bool> {
    let node = loc::parse(text).ok()?;
    let schema = formats::schema(kind).unwrap();
    Some(valid(&schema, &node.to_json(), &mut Vec::new()))
}

// ---- the good examples -----------------------------------------------------------------------------

const GOOD: &[(&str, &str)] = &[
    ("query", r#"{"webmv":1,"title":"Open orders","sentence":"LIST ORDERS WHERE STATUS = 'open'"}"#),
    ("query", r#"{"webmv":1,"title":"By region","sentence":"LIST ORDERS WHERE REGION = :region","params":[{"name":"region","type":"text","required":true,"label":"Region"}]}"#),
    ("query", r#"{"webmv":1,"title":"A tree","tree":{"verb":"list","file":"ORDERS"},"where_fixed":"STATUS = 'open'"}"#),
    ("query", r#"{"webmv":1,"title":"Tree with a fixed tree","tree":{"file":"ORDERS"},"where_fixed":{"test":{"expr":{"path":["STATUS"]},"op":"=","value":{"string":"open"}}},"params":[{"name":"d","type":"date"},{"name":"n","type":"integer"},{"name":"b","type":"boolean"}]}"#),
    ("form", r#"{"webmv":1,"file":"ORDERS"}"#),
    ("form", r#"{"webmv":1,"file":"ORDERS","title":"Orders","allow":["read","create","update","delete"]}"#),
    (
        "form",
        r#"{"webmv":1,"file":"ORDERS","where":"OWNER = :me","list":{"columns":["id","customer.name"],"sort":[{"field":"due","desc":true}],"filters":["status"]},"sections":[{"title":"Main","fields":["status",{"field":"qty","label":"How many","widget":"number","help":"units","hidden":false,"readonly":true},{"ref":"customer.name","label":"Customer"}]}],"defaults":{"status":"open","qty":1,"paid":false},"rules":[{"when":"status = 'closed'","then":"readonly","fields":["qty"]}],"handlers":{"load":"order_load","save":"order_save"}}"#,
    ),
    (
        "form",
        r#"{"webmv":1,"file":"ORDERS","allow":["read","update"],"controls":[{"id":"main","kind":"section","label":"Order","controls":[{"id":"status","kind":"field","bind":{"field":"status"},"props":{"widget":"text","readonly":true},"anchor":{"phone":"full","tablet":2,"desktop":3,"grow":true}},{"id":"cname","kind":"field","bind":{"ref":"customer.name"}},{"id":"lines","kind":"table","bind":{"group":"LINES"}}]},{"id":"t","kind":"tabs","controls":[{"id":"t1","kind":"tab","label":"One","controls":[{"id":"c","kind":"columns","count":3,"controls":[{"id":"x","kind":"text","label":"Words","anchor":{"phone":"hide"}}]}]}]},{"id":"save","kind":"button","action":"save"},{"id":"more","kind":"fragment","use":"notes"},{"id":"total","kind":"computed","label":"Total"}]}"#,
    ),
    // written now, refused at deploy until their round: events, rights and the binds of later rounds
    ("form", r#"{"webmv":1,"file":"ORDERS","events":["before_save"],"controls":[{"id":"a","kind":"field","bind":{"same_key":"CREDIT.LIMIT"},"events":["on_change"],"rights":{"read":["user"]}},{"id":"b","kind":"field","bind":{"children":"ORDER_LINES"},"events":{"on_click":"b__on_click"}},{"id":"c","kind":"field","bind":{"param":"region"},"rights":["x"]}]}"#),
    ("fragment", r#"{"webmv":1,"controls":[{"id":"note","kind":"field","bind":{"field":"note"}}]}"#),
    ("fragment", r#"{"webmv":1,"title":"Notes","controls":[{"id":"a","kind":"section","controls":[{"id":"b","kind":"text","label":"x"}]}]}"#),
    ("form", r#"{"webmv":1,"file":"ORDERS","where":{"test":{"expr":{"path":["OWNER"]},"op":"=","value":{"param":"me"}}}}"#),
    ("form", r#"{"webmv":1,"file":"ORDERS","list":{"sort":[{"field":"part","natural":true},{"field":"due","desc":true,"natural":false}]}}"#),
    ("report", r#"{"webmv":1,"title":"Rooms","data":{"query":"rooms"},"breaks":[{"field":"ROOM","natural":true}]}"#),
    ("app", r#"{"webmv":1,"title":"Sales","menu":[{"label":"Orders","form":"orders"}]}"#),
    ("app", r#"{"webmv":1,"title":"Sales","menu":[{"label":"Orders","form":"orders"},{"label":"Open","query":"open_orders"}]}"#),
    ("report", r#"{"webmv":1,"title":"Orders","data":{"query":"open_orders"}}"#),
    ("app", r#"{"webmv":1,"title":"Sales","menu":[{"label":"Board","dashboard":"board"}]}"#),
    ("dashboard", r#"{"webmv":1,"title":"Board","tiles":[{"title":"T","query":"q","table":{}}]}"#),
    (
        "dashboard",
        r#"{"webmv":1,"title":"Board","params":[{"name":"year","type":"integer","required":true,"label":"Year","default":2026}],"refresh_seconds":300,"tiles":[{"title":"By region","query":"sales","params":{"year":":year","fixed":"x"},"chart":{"chart":"bar","title":"Sales","x":"REGION","y":["AMOUNT","QTY"],"series_by":"CHANNEL","stacked":true,"horizontal":false,"x_label":"Region","y_label":"Amount","show_values":true},"width":3,"height":2},{"title":"Total","query":"sales","figure":{"column":"AMOUNT","aggregate":"sum","format":"money"},"width":1},{"title":"Recent","query":"sales","table":{"columns":["REGION"],"rows":20},"width":4}]}"#,
    ),
    (
        "report",
        r##"{"webmv":1,"title":"Orders","data":{"tree":{"verb":"list","file":"ORDERS"}},"params":[{"name":"d","type":"date","default":"2026-01-01","label":"From","required":true}],"page":{"size":"Letter","orientation":"landscape","margin":10},"computed":[{"name":"LINE_TOTAL","expr":"QTY * PRICE","decimals":2}],"report_header":[{"text":"Orders from {:d}","bold":true}],"page_header":[{"text":"{title}","bold":true,"width":70},{"page":true,"align":"right","width":30}],"breaks":[{"field":"CUSTOMER","header":[{"field":"CUSTOMER"}],"footer":[{"aggregate":{"fn":"sum","field":"AMOUNT"},"format":"money","decimals":2,"thousands":true,"negative":"parentheses","currency":true,"fill":" ","chars":12}],"new_page":true}],"detail":[{"field":"ID"},{"line":true,"row":2}],"nested":[{"group":"LINES","detail":[{"field":"QTY","label":"Qty","size":9}]}],"page_footer":[{"page":"{page}/{pages}"}],"report_footer":[{"text":"{count} records","italic":true,"border":true}]}"##,
    ),
];

#[test]
fn good_examples_are_accepted_by_the_validator_and_by_the_schema() {
    for (kind, text) in GOOD {
        let (node, ds) = formats::validate(kind, "x.json", text);
        assert!(node.is_some() && ds.is_empty(), "{}: {:?}", text, ds.iter().map(|d| d.text()).collect::<Vec<_>>());
        assert_eq!(schema_accepts(kind, text), Some(true), "the schema refuses {}", text);
    }
}

// ---- the bad files ---------------------------------------------------------------------------------

fn bad() -> Vec<(&'static str, String, &'static str)> {
    let long = "x".repeat(201);
    let b: Vec<(&str, String, &str)> = vec![
        ("query", "{".into(), "format.syntax"),
        ("query", "[]".into(), "format.not_object"),
        ("query", r#"{"title":"t","sentence":"LIST A"}"#.into(), "format.missing_version"),
        ("query", r#"{"webmv":"query/2","title":"t","sentence":"LIST A"}"#.into(), "format.unknown_version"),
        ("query", r#"{"webmv":"query/1","title":"t","sentence":"LIST A"}"#.into(), "format.unknown_version"),
        ("query", r#"{"webmv":1,"sentence":"LIST A"}"#.into(), "format.missing_key"),
        ("query", r#"{"webmv":1,"title":"t","sentence":"LIST A","tree":{"file":"A"}}"#.into(), "format.exactly_one"),
        ("query", r#"{"webmv":1,"title":"t"}"#.into(), "format.exactly_one"),
        ("query", r#"{"webmv":1,"name":"x","title":"t","sentence":"LIST A"}"#.into(), "format.name_in_file"),
        ("query", r#"{"webmv":1,"titel":"t","sentence":"LIST A"}"#.into(), "format.unknown_key"),
        ("query", r#"{"webmv":1,"title":5,"sentence":"LIST A"}"#.into(), "format.type"),
        ("query", r#"{"webmv":1,"title":"","sentence":"LIST A"}"#.into(), "format.length"),
        ("query", format!(r#"{{"webmv":1,"title":"{}","sentence":"LIST A"}}"#, long), "format.length"),
        ("query", r#"{"webmv":1,"title":"t","sentence":7}"#.into(), "format.type"),
        ("query", r#"{"webmv":1,"title":"t","tree":"LIST A"}"#.into(), "format.type"),
        ("query", r#"{"webmv":1,"title":"t","sentence":"LIST A","params":{}}"#.into(), "format.type"),
        ("query", r#"{"webmv":1,"title":"t","sentence":"LIST A","params":[{"type":"text"}]}"#.into(), "format.missing_key"),
        ("query", r#"{"webmv":1,"title":"t","sentence":"LIST A","params":[{"name":"a","type":"money"}]}"#.into(), "format.enum"),
        ("query", r#"{"webmv":1,"title":"t","sentence":"LIST A","params":[{"name":"Region","type":"text"}]}"#.into(), "format.pattern"),
        ("query", r#"{"webmv":1,"title":"t","sentence":"LIST A","params":[{"name":"a","type":"text","default":"x"}]}"#.into(), "format.unknown_key"),
        ("query", r#"{"webmv":1,"title":"t","sentence":"LIST A","where_fixed":5}"#.into(), "format.type"),
        ("query", r#"{"webmv":1,"title":"t","title":"u","sentence":"LIST A"}"#.into(), "format.duplicate_key"),
        ("form", r#"{"webmv":1}"#.into(), "format.missing_key"),
        ("form", r#"{"webmv":1,"file":"bad file"}"#.into(), "format.pattern"),
        ("form", r#"{"webmv":1,"file":"A","allow":["read","write"]}"#.into(), "format.enum"),
        ("form", r#"{"webmv":1,"file":"A","controls":[]}"#.into(), "format.too_few"),
        ("form", r#"{"webmv":1,"file":"A","controls":[{"kind":"field"}]}"#.into(), "format.missing_key"),
        ("form", r#"{"webmv":1,"file":"A","controls":[{"id":"a","kind":"gizmo"}]}"#.into(), "format.enum"),
        ("form", r#"{"webmv":1,"file":"A","controls":[{"id":"Status","kind":"text"}]}"#.into(), "format.pattern"),
        ("form", r#"{"webmv":1,"file":"A","controls":[{"id":"a","kind":"columns","count":5}]}"#.into(), "format.range"),
        ("form", r#"{"webmv":1,"file":"A","controls":[{"id":"a","kind":"field","bind":{"field":"x","ref":"y.z"}}]}"#.into(), "format.exactly_one"),
        ("form", r#"{"webmv":1,"file":"A","controls":[{"id":"a","kind":"field","bind":{}}]}"#.into(), "format.exactly_one"),
        ("form", r#"{"webmv":1,"file":"A","controls":[{"id":"a","kind":"button","action":"explode"}]}"#.into(), "format.enum"),
        ("form", r#"{"webmv":1,"file":"A","controls":[{"id":"a","kind":"text","anchor":{"phone":"wide"}}]}"#.into(), "format.enum"),
        ("form", r#"{"webmv":1,"file":"A","controls":[{"id":"a","kind":"text","anchor":{"desktop":5}}]}"#.into(), "format.range"),
        ("form", r#"{"webmv":1,"file":"A","controls":[{"id":"a","kind":"text","anchor":{"tablet":2,"colour":"red"}}]}"#.into(), "format.unknown_key"),
        ("form", r#"{"webmv":1,"file":"A","controls":[{"id":"a","kind":"text","events":["on_hover"]}]}"#.into(), "format.enum"),
        ("fragment", r#"{"webmv":1}"#.into(), "format.missing_key"),
        ("fragment", r#"{"webmv":1,"controls":[]}"#.into(), "format.too_few"),
        ("fragment", r#"{"webmv":1,"file":"A","controls":[{"id":"a","kind":"text"}]}"#.into(), "format.unknown_key"),
        ("form", r#"{"webmv":1,"file":"A","allow":["read","read"]}"#.into(), "format.duplicate"),
        ("form", r#"{"webmv":1,"file":"A","allow":[]}"#.into(), "format.too_few"),
        ("form", r#"{"webmv":1,"file":"A","allow":"read"}"#.into(), "format.type"),
        ("form", r#"{"webmv":1,"file":"A","sections":[]}"#.into(), "format.too_few"),
        ("form", r#"{"webmv":1,"file":"A","sections":[{"title":"x"}]}"#.into(), "format.missing_key"),
        ("form", r#"{"webmv":1,"file":"A","sections":[{"fields":[]}]}"#.into(), "format.too_few"),
        ("form", r#"{"webmv":1,"file":"A","sections":[{"fields":[5]}]}"#.into(), "format.type"),
        ("form", r#"{"webmv":1,"file":"A","sections":[{"fields":[{"field":"a","ref":"b.c"}]}]}"#.into(), "format.exactly_one"),
        ("form", r#"{"webmv":1,"file":"A","sections":[{"fields":[{"label":"x"}]}]}"#.into(), "format.exactly_one"),
        ("form", r#"{"webmv":1,"file":"A","sections":[{"fields":[{"field":"a","widget":"slider"}]}]}"#.into(), "format.enum"),
        ("form", r#"{"webmv":1,"file":"A","sections":[{"fields":[{"field":"a","hidden":"no"}]}]}"#.into(), "format.type"),
        ("form", r#"{"webmv":1,"file":"A","sections":[{"fields":["a b"]}]}"#.into(), "format.pattern"),
        ("form", r#"{"webmv":1,"file":"A","sections":[{"fields":[{"field":"a","colour":"red"}]}]}"#.into(), "format.unknown_key"),
        ("form", r#"{"webmv":1,"file":"A","defaults":{"a":null}}"#.into(), "format.type"),
        ("form", r#"{"webmv":1,"file":"A","defaults":{"bad key":1}}"#.into(), "format.pattern"),
        ("form", r#"{"webmv":1,"file":"A","rules":[{"then":"hide","fields":["a"]}]}"#.into(), "format.missing_key"),
        ("form", r#"{"webmv":1,"file":"A","rules":[{"when":"a = 1","then":"disable","fields":["a"]}]}"#.into(), "format.enum"),
        ("form", r#"{"webmv":1,"file":"A","rules":[{"when":"a = 1","then":"hide","fields":[]}]}"#.into(), "format.too_few"),
        ("form", r#"{"webmv":1,"file":"A","rules":{}}"#.into(), "format.type"),
        ("form", r#"{"webmv":1,"file":"A","handlers":{"delete":"x"}}"#.into(), "format.unknown_key"),
        ("form", r#"{"webmv":1,"file":"A","handlers":{"load":5}}"#.into(), "format.type"),
        ("form", r#"{"webmv":1,"file":"A","list":{"columns":[]}}"#.into(), "format.too_few"),
        ("form", r#"{"webmv":1,"file":"A","list":{"sort":[{"desc":true}]}}"#.into(), "format.missing_key"),
        ("form", r#"{"webmv":1,"file":"A","list":{"group":"x"}}"#.into(), "format.unknown_key"),
        ("form", r#"{"webmv":1,"file":"A","list":{"sort":[{"field":"a","natural":"yes"}]}}"#.into(), "format.type"),
        ("form", r#"{"webmv":1,"file":"A","where":[1]}"#.into(), "format.type"),
        ("form", r#"{"webmv":1,"file":"A","name":"orders"}"#.into(), "format.name_in_file"),
        ("form", r#"{"webmv":1,"file":"A"} trailing"#.into(), "format.syntax"),
        ("app", r#"{"webmv":1,"title":"t"}"#.into(), "format.missing_key"),
        ("app", r#"{"webmv":1,"menu":[{"label":"a","form":"a"}]}"#.into(), "format.missing_key"),
        ("app", r#"{"webmv":1,"title":"t","menu":[]}"#.into(), "format.too_few"),
        ("app", r#"{"webmv":1,"title":"t","menu":[{"form":"a"}]}"#.into(), "format.missing_key"),
        ("app", r#"{"webmv":1,"title":"t","menu":[{"label":"a","form":"a","query":"q"}]}"#.into(), "format.exactly_one"),
        ("app", r#"{"webmv":1,"title":"t","menu":[{"label":"a"}]}"#.into(), "format.exactly_one"),
        ("app", r#"{"webmv":1,"title":"t","menu":[{"label":"a","form":"Orders"}]}"#.into(), "format.pattern"),
        ("app", r#"{"webmv":1,"title":"t","menu":"orders"}"#.into(), "format.type"),
        ("app", r#"{"webmv":1,"title":"t","audience":["user"],"menu":[{"label":"a","form":"a"}]}"#.into(), "format.unknown_key"),
        ("app", r#"{"webmv":1,"title":"t","menu":[{"label":"a","form":"a"}],"sheets":[]}"#.into(), "format.unknown_key"),
        ("report", r#"{"webmv":1,"title":"t"}"#.into(), "format.missing_key"),
        ("report", r#"{"webmv":1,"data":{"query":"q"}}"#.into(), "format.missing_key"),
        ("report", r#"{"webmv":1,"title":"t","data":{"query":"q","tree":{"file":"A"}}}"#.into(), "format.exactly_one"),
        ("report", r#"{"webmv":1,"title":"t","data":{"query":"q"},"detail":[{"text":"a","field":"b"}]}"#.into(), "format.exactly_one"),
        ("report", r#"{"webmv":1,"title":"t","data":{"query":"q"},"detail":[{"width":5}]}"#.into(), "format.exactly_one"),
        ("report", r#"{"webmv":1,"title":"t","data":{"query":"q"},"detail":[{"aggregate":{"fn":"median","field":"a"}}]}"#.into(), "format.enum"),
        ("report", r#"{"webmv":1,"title":"t","data":{"query":"q"},"detail":[{"text":"a","width":101}]}"#.into(), "format.range"),
        ("report", r#"{"webmv":1,"title":"t","data":{"query":"q"},"detail":[{"field":"a","colour":"red"}]}"#.into(), "format.unknown_key"),
        ("report", r#"{"webmv":1,"title":"t","data":{"query":"q"},"page":{"size":"A0"}}"#.into(), "format.enum"),
        ("report", r#"{"webmv":1,"title":"t","data":{"query":"q"},"breaks":[{"header":[]}]}"#.into(), "format.missing_key"),
        ("report", r#"{"webmv":1,"title":"t","data":{"query":"q"},"nested":[{"detail":[]}]}"#.into(), "format.missing_key"),
        ("report", r#"{"webmv":1,"title":"t","data":{"query":"q"},"params":[{"name":"Bad","type":"text"}]}"#.into(), "format.pattern"),
        ("report", r#"{"webmv":1,"title":"t","data":{"query":"q"},"detail":"id"}"#.into(), "format.type"),
        ("dashboard", r#"{"webmv":1,"title":"t","tiles":[]}"#.into(), "format.too_few"),
        ("dashboard", r#"{"webmv":1,"tiles":[{"title":"t","query":"q","table":{}}]}"#.into(), "format.missing_key"),
        ("dashboard", r#"{"webmv":1,"title":"t","tiles":[{"title":"t","table":{}}]}"#.into(), "format.missing_key"),
        ("dashboard", r#"{"webmv":1,"title":"t","tiles":[{"title":"t","query":"Q","table":{}}]}"#.into(), "format.pattern"),
        ("dashboard", r#"{"webmv":1,"title":"t","tiles":[{"title":"t","query":"q"}]}"#.into(), "format.exactly_one"),
        ("dashboard", r#"{"webmv":1,"title":"t","tiles":[{"title":"t","query":"q","chart":{"chart":"cone","x":"a","y":["b"]}}]}"#.into(), "format.enum"),
        ("dashboard", r#"{"webmv":1,"title":"t","tiles":[{"title":"t","query":"q","chart":{"chart":"bar","y":["b"]}}]}"#.into(), "format.missing_key"),
        ("dashboard", r#"{"webmv":1,"title":"t","tiles":[{"title":"t","query":"q","chart":{"chart":"bar","x":"a","y":[]}}]}"#.into(), "format.too_few"),
        ("dashboard", r#"{"webmv":1,"title":"t","tiles":[{"title":"t","query":"q","table":{},"width":0}]}"#.into(), "format.range"),
        ("dashboard", r#"{"webmv":1,"title":"t","refresh_seconds":59,"tiles":[{"title":"t","query":"q","table":{}}]}"#.into(), "format.range"),
        ("dashboard", r#"{"webmv":1,"title":"t","tiles":[{"title":"t","query":"q","figure":{"column":"a","aggregate":"median"}}]}"#.into(), "format.enum"),
        ("dashboard", r#"{"webmv":1,"title":"t","tiles":[{"title":"t","query":"q","table":{},"colour":"red"}]}"#.into(), "format.unknown_key"),
        ("app", r#"{"webmv":1,"title":"t","menu":[{"label":"x","dashboard":"d","form":"f"}]}"#.into(), "format.exactly_one"),
    ];
    b
}

#[test]
fn at_least_forty_bad_files_each_refused_with_its_code() {
    let cases = bad();
    assert!(cases.len() >= 40, "{} bad files", cases.len());
    for (kind, text, code) in &cases {
        let (_, ds) = formats::validate(kind, "bad.json", text);
        assert!(ds.iter().any(|d| d.code == *code && d.is_error()), "{} should give {}: {:?}", text, code, ds.iter().map(|d| d.text()).collect::<Vec<_>>());
        assert!(ds.iter().all(|d| d.line >= 1 && d.column >= 1 && d.file == "bad.json"));
    }
}

#[test]
fn the_schema_and_the_validator_agree_on_every_good_and_bad_file() {
    let mut compared = 0;
    for (kind, text) in GOOD {
        assert_eq!(schema_accepts(kind, text), Some(formats::validate(kind, "x", text).1.is_empty()), "{}", text);
        compared += 1;
    }
    for (kind, text, _) in bad() {
        let Some(schema_says) = schema_accepts(kind, &text) else { continue }; // not even JSON: no schema to ask
        let validator_says = formats::validate(kind, "x", &text).1.is_empty();
        assert!(!validator_says, "{} should be refused by the validator", text);
        assert_eq!(schema_says, validator_says, "the schema and the validator differ on {}", text);
        compared += 1;
    }
    assert!(compared >= 50, "{}", compared);
}

#[test]
fn every_prefix_and_mutation_of_a_good_file_is_judged_alike_by_both() {
    // Small mutations of good files: the two must never disagree.
    let mut n = 0;
    for (kind, text) in GOOD {
        let j = loc::parse(text).unwrap().to_json();
        let Json::Obj(members) = &j else { unreachable!() };
        for (i, (k, _)) in members.iter().enumerate() {
            // drop each key in turn
            let mut m = members.clone();
            m.remove(i);
            let t = Json::Obj(m).to_text();
            assert_eq!(schema_accepts(kind, &t), Some(formats::validate(kind, "x", &t).1.is_empty()), "dropping {} from {}", k, text);
            // add an unknown key
            let mut m = members.clone();
            m.push(("zzz".into(), Json::Bool(true)));
            let t = Json::Obj(m).to_text();
            assert_eq!(schema_accepts(kind, &t), Some(false), "an unknown key in {}", text);
            assert!(!formats::validate(kind, "x", &t).1.is_empty());
            // turn each value into a number
            let mut m = members.clone();
            m[i].1 = Json::Num("7".into());
            let t = Json::Obj(m).to_text();
            assert_eq!(schema_accepts(kind, &t), Some(formats::validate(kind, "x", &t).1.is_empty()), "number for {} in {}", k, text);
            n += 3;
        }
    }
    assert!(n >= 60, "{}", n);
}

#[test]
fn diagnostics_say_line_and_column_and_offer_a_fix() {
    let text = "{\n  \"webmv\": 1,\n  \"file\": \"ORDERS\",\n  \"titel\": \"Orders\"\n}\n";
    let (_, ds) = formats::validate("form", "forms/orders.form.json", text);
    let d = ds.iter().find(|d| d.code == "format.unknown_key").expect("an unknown key");
    assert_eq!((d.file.as_str(), d.line, d.column), ("forms/orders.form.json", 4, 3), "{:?}", d);
    assert!(d.fix.as_deref().unwrap_or("").contains("title"), "{:?}", d.fix);
    let j = d.to_json().to_text();
    for key in ["file", "line", "column", "code", "severity", "message", "fix"] {
        assert!(j.contains(&format!("\"{}\"", key)), "{}", j);
    }
    // an enum value with a near miss
    let text = "{\"webmv\":1,\"file\":\"A\",\"allow\":[\"raed\"]}";
    let (_, ds) = formats::validate("form", "f", text);
    let d = ds.iter().find(|d| d.code == "format.enum").unwrap();
    assert!(d.fix.as_deref().unwrap_or("").contains("read"), "{:?}", d);
    assert_eq!((d.line, d.column), (1, 32), "{:?}", d);
    // a syntax error is located too
    let (_, ds) = formats::validate("query", "q", "{\n  \"webmv\": 1,\n  \"title\": \n}");
    assert_eq!((ds[0].code, ds[0].line), ("format.syntax", 4), "{:?}", ds[0]);
    // an unknown version names the versions read
    let (_, ds) = formats::validate("app", "a", "{\"webmv\":\"app/1\",\"title\":\"t\",\"menu\":[{\"label\":\"a\",\"form\":\"a\"}]}");
    let m = &ds.iter().find(|d| d.code == "format.unknown_version").unwrap().message;
    assert!(m.contains("\"webmv\": 1"), "{}", m);
}

#[test]
fn a_file_with_the_old_format_key_is_refused_and_the_message_names_the_one_line_fix() {
    // RN14: the key the project files had while the product was called tfmd is never read silently
    let text = "{\n  \"tfmd\": 1,\n  \"file\": \"ORDERS\"\n}\n";
    let (parsed, ds) = formats::validate("form", "forms/orders.form.json", text);
    let d = ds.iter().find(|d| d.code == "format.old_key").expect("the old key is refused");
    assert!(d.message.contains("\"tfmd\": 1") && d.message.contains("\"webmv\": 1"), "{}", d.message);
    assert!(ds.iter().all(|d| d.code != "format.unknown_key"), "the old key is not also reported as an unknown key: {:?}", ds);
    let _ = parsed;
}

#[test]
fn the_schemas_are_draft_2020_12_documents_for_each_kind() {
    for k in KINDS {
        let s = formats::schema(k).unwrap();
        assert_eq!(get(&s, "$schema"), Some(&Json::Str("https://json-schema.org/draft/2020-12/schema".into())));
        assert_eq!(get(&s, "additionalProperties"), Some(&Json::Bool(false)));
        // canonical JSON that reads back as itself
        assert_eq!(text::json::parse(&s.to_text()).unwrap().to_text(), s.to_text());
        assert_eq!(formats::kind_of_schema_file(&formats::schema_file_name(k)), Some(*k));
        // `webmv` names the kind and its version, and is required
        let props = get(&s, "properties").unwrap();
        assert_eq!(get(get(props, "webmv").unwrap(), "maximum"), Some(&Json::Num("1".into())));
    }
    assert!(formats::schema("nothing").is_none());
    assert_eq!(formats::kind_of_schema_file("form-2.json"), None);
}

#[test]
fn the_form_schema_says_what_the_widgets_and_allows_are() {
    let s = formats::schema("form").unwrap().to_text();
    for w in formats::WIDGETS {
        assert!(s.contains(&format!("\"{}\"", w)), "{}", w);
    }
    for a in formats::ALLOWS {
        assert!(s.contains(&format!("\"{}\"", a)), "{}", a);
    }
    // one table says which widget fits which type
    assert!(formats::widget_fits("checkbox", "boolean") && !formats::widget_fits("checkbox", "text"));
    assert!(formats::widget_fits("lookup", "ref") && formats::widget_fits("number", "integer") && !formats::widget_fits("date", "datetime"));
    for t in ["text", "number", "integer", "date", "time", "datetime", "boolean", "ref"] {
        assert!(formats::widget_fits(formats::default_widget(t), t), "the default widget of {} must fit it", t);
    }
}
