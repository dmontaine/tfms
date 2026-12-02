// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Backups stage 0: the keys the system database keeps in its key file (the token key, the TOTP seal key, the AI provider
//! seal key) are generation 1 = what every earlier build derived from the master key, so a token and a second-factor
//! sign-in made BEFORE the move work AFTER it.  Tested on a COPY of the format-2 fixture (`cleanroom/fixtures/format2`,
//! made by the build before this one; its MANIFEST holds the made-up credentials).

use auth::jx::Get;
use auth::totp;
use auth::{Config, System};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../cleanroom/fixtures/format2")
}

fn copy_tree(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    std::fs::set_permissions(dst, std::fs::Permissions::from_mode(0o700)).unwrap();
    for e in std::fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let to = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), &to).unwrap();
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
}

#[test]
fn a_token_and_a_second_factor_made_before_the_move_work_after_it() {
    let src = fixture();
    if !src.join("data").is_dir() {
        eprintln!("the format-2 fixture is not at {}: skipped", src.display());
        return;
    }
    let root = std::env::temp_dir().join(format!("wmv-moved-keys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    copy_tree(&src.join("data"), &root.join("data"));
    std::fs::copy(src.join("master.hex"), root.join("master.hex")).unwrap();
    std::fs::set_permissions(root.join("master.hex"), std::fs::Permissions::from_mode(0o600)).unwrap();
    let master = db::master::load(&root.join("master.hex")).unwrap();
    let manifest = text::json::parse(&std::fs::read_to_string(src.join("MANIFEST.json")).unwrap()).unwrap();

    // opening the system database moves it from format 2 to 3
    let sys = System::open(&root.join("data"), &master, Config::default()).unwrap();
    let base = root.join("data").join("system");
    assert_eq!(db::migrate::format_of(&base, &master).unwrap(), Some(store::FORMAT));
    assert_eq!(&std::fs::read(format!("{}.key", base.display())).unwrap()[..8], b"TFMDKEY\x02");
    assert!(root.join("data").join("system.format2").is_dir(), "the old files are kept");

    // the tokens: genuine ones are found by their text (the stored hash is under the token key of generation 1), the revoked one is not
    let now_ms = journal::audit::now_ms();
    let tokens = manifest.arr("tokens").expect("the manifest lists the tokens");
    assert!(tokens.len() >= 5);
    // (the people's tokens expire 2027-11-25 and the service user's 2028-11-24: after the first, only the revoked one is checked)
    let expired = now_ms > 1_827_000_000_000;
    let mut found = 0;
    for t in tokens {
        let (text, revoked) = (t.str("token").unwrap(), t.boolean("revoked").unwrap());
        let got = sys.token_from_text(text);
        if revoked {
            assert!(got.is_none(), "{}: a revoked token stays revoked", t.str("name").unwrap());
        } else if !expired {
            let tok = got.unwrap_or_else(|| panic!("{}: a token made before the move does not authenticate after it", t.str("name").unwrap()));
            assert_eq!(tok.id, t.str("id").unwrap());
            found += 1;
        }
    }
    assert!(expired || found >= 3, "{} tokens authenticated", found);
    // a wrong secret is not accepted
    assert!(sys.token_from_text("wmv_90b295c4e945_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA").is_none());
    assert!(sys.token_from_text("tfmd_90b295c4e945_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA").is_none());

    // the second factor: tom's secret opens under the TOTP seal key, and a code made from it is accepted
    let tom = sys.user("tom").unwrap().expect("tom");
    let secret = sys.totp_secret(&tom).expect("the sealed second-factor secret still opens");
    let want = totp::base32_decode(manifest.get("totp_secrets").and_then(|o| o.str("tom")).unwrap()).unwrap();
    assert_eq!(secret, want, "the secret made before the move");
    let secs = now_ms / 1000;
    let code = format!("{:06}", totp::totp(&secret, secs, 6));
    assert!(totp::verify_totp(&secret, secs, &code).is_some());
    // and a password sign-in, which needs nothing of the keys but the database itself
    assert!(sys.authenticate("dev", "dev-sign-in-pw-1", "local").is_ok());
    drop(sys);
    let _ = std::fs::remove_dir_all(&root);
}
