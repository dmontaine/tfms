// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! BASIC batch 2b part 2, stage 0 (names table rows 2, 16): the offline catalog `--catalog FILE` and the reserved-name lists of
//! `basic describe`.

use basic_check::*;

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("tfmd-names-stage0-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn the_offline_catalog_is_read_with_its_files_and_every_kind_of_field_name() {
    let d = scratch("load");
    let f = d.join("catalog.json");
    std::fs::write(
        &f,
        r#"{"files":[{"name":"Orders","fields":[{"name":"Amount"},{"name":"status"}],"relationships":[{"name":"customer"}],"groups":[{"name":"lines"}],"reverse_relationships":[]},{"name":"customers","fields":[{"name":"name"}]}]}"#,
    )
    .unwrap();
    let c = Catalog::load(&f).unwrap();
    assert_eq!(c.files.len(), 2);
    let o = &c.files["orders"];
    for n in ["amount", "status", "customer", "lines"] {
        assert!(o.contains(n), "{n} in {o:?}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn an_absent_or_wrong_catalog_file_is_an_error_naming_the_file() {
    let d = scratch("bad");
    let missing = d.join("no-such-catalog.json");
    let e = Catalog::load(&missing).unwrap_err();
    assert!(e.contains("no-such-catalog.json"), "{e}");
    let junk = d.join("junk.json");
    std::fs::write(&junk, "not json").unwrap();
    assert!(Catalog::load(&junk).unwrap_err().contains("junk.json"));
    let nofiles = d.join("nofiles.json");
    std::fs::write(&nofiles, "{}").unwrap();
    assert!(Catalog::load(&nofiles).unwrap_err().contains("files"));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn describe_carries_the_reserved_name_lists() {
    let text = describe::describe_json().pretty();
    for key in ["reserved_field_names", "reserved_file_names", "reserved_program_names"] {
        assert!(text.contains(key), "{key}");
    }
    // `id` is a reserved field name, a type word a reserved file name, a built-in object a reserved program name
    let fields = text.split("\"reserved_field_names\"").nth(1).unwrap();
    assert!(fields.split(']').next().unwrap().contains("\"id\""));
    let files = text.split("\"reserved_file_names\"").nth(1).unwrap();
    assert!(files.split(']').next().unwrap().contains("\"datetime\""));
    let progs = text.split("\"reserved_program_names\"").nth(1).unwrap();
    assert!(progs.split(']').next().unwrap().contains("\"session\""));
}
