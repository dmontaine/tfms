// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The stored forms of dates and times (storage format 2): a checked field given the ISO form stores
//! the digits, the ISO view shows it back, an `allowed` list written in ISO still means the same.

use catalog::rules::Temporal;
use catalog::{FieldType, Validity};

#[test]
fn the_view_converts_to_iso_and_input_converts_back_value_by_value() {
    let mut meta = catalog::FileMeta { row: catalog::FileRow::new("V", 32), def: None };
    let mut d = catalog::FileDef::new("V");
    d.fields.push(catalog::FieldDef::new(1, 1, "WHEN", FieldType::DateTime));
    let mut days = catalog::FieldDef::new(2, 2, "DAYS", FieldType::Date);
    days.shape = catalog::Shape::Multi;
    d.fields.push(days);
    d.fields.push(catalog::FieldDef::new(3, 3, "NOTE", FieldType::Text));
    meta.def = Some(d);
    let tp = Temporal::of(&meta);
    let stored = "2026040105050000\u{1d}20260403\u{1e}11/12/26\u{1e}20260404\u{1d}2026-04-01";
    let shown = String::from_utf8(tp.to_iso(stored.as_bytes()).unwrap()).unwrap();
    assert_eq!(shown, "2026-04-01T05:05:00Z\u{1d}2026-04-03\u{1e}11/12/26\u{1e}2026-04-04\u{1d}2026-04-01", "text is never touched, an invalid value is shown as it is");
    let back = String::from_utf8(tp.from_input(shown.as_bytes()).unwrap()).unwrap();
    assert_eq!(back, "2026040105050000\u{1d}20260403\u{1e}11/12/26\u{1e}20260404\u{1d}2026-04-01");
    assert!(tp.from_input(back.as_bytes()).is_none(), "digits are already the stored form");
    assert_eq!(FieldType::Date.validity("2026-04-01"), Validity::Invalid);
}
