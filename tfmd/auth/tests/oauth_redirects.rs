// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Redirect URIs by rule (oauth-design.md 3a): what may be registered, and what matches at request time - byte for byte, except the
//! free port of a loopback registration.  The rule is string operations, so the tricks of the review each have a case here.

use auth::oauth::{check_redirect, redirect_matches, RedirectKind};

fn reg(uris: &[&str]) -> Vec<String> {
    uris.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_forms_that_may_be_registered() {
    assert_eq!(check_redirect("https://app.example.com/cb", false), Ok(RedirectKind::Https));
    assert_eq!(check_redirect("https://app.example.com:8443/cb?x=1", false), Ok(RedirectKind::Https));
    assert_eq!(check_redirect("http://127.0.0.1/cb", false), Ok(RedirectKind::Loopback));
    assert_eq!(check_redirect("http://[::1]/cb", false), Ok(RedirectKind::Loopback));
    assert_eq!(check_redirect("vscode://publisher.app/callback", false), Ok(RedirectKind::PrivateScheme));
    assert_eq!(check_redirect("com.example.app:/oauth2redirect", false), Ok(RedirectKind::PrivateScheme));
    assert_eq!(check_redirect("cursor://anysphere.cursor-retrieval/cb", false), Ok(RedirectKind::PrivateScheme));
    assert_eq!(check_redirect("http://localhost/cb", true), Ok(RedirectKind::Localhost));
}

#[test]
fn the_forms_that_may_not() {
    for (uri, allow) in [
        ("http://localhost/cb", false),
        ("http://example.com/cb", false),
        ("http://127.0.0.1@evil.example/cb", false),
        ("https://user@app.example.com/cb", false),
        ("https://user:pw@app.example.com/cb", false),
        ("https://app.example.com/cb#frag", false),
        ("https://*.example.com/cb", false),
        ("https://app.example.com/*", false),
        ("https://app.example.com", false),
        ("HTTPS://app.example.com/cb", false),
        ("https://APP.example.com/cb", false),
        ("javascript:alert(1)", false),
        ("data:text/html,x", false),
        ("file:///etc/passwd", false),
        ("vbscript:x", false),
        ("blob:https://a.example.com/x", false),
        ("about:blank", false),
        ("ws://127.0.0.1/cb", false),
        ("wss://app.example.com/cb", false),
        ("myapp:cb", false),
        ("myapp://user@host/cb", false),
        ("", false),
        ("/relative", false),
        ("https://app.example.com/cb d", false),
        ("https://app.example.com/c\u{e9}", false),
    ] {
        assert!(check_redirect(uri, allow).is_err(), "{:?} must be refused", uri);
    }
}

#[test]
fn a_loopback_port_is_free_and_nothing_else_is() {
    let r = reg(&["http://127.0.0.1/cb"]);
    for ok in ["http://127.0.0.1/cb", "http://127.0.0.1:1/cb", "http://127.0.0.1:8080/cb", "http://127.0.0.1:65535/cb", "http://127.0.0.1:00080/cb"] {
        assert!(redirect_matches(&r, ok, false), "{} matches", ok);
    }
    for bad in [
        "http://127.0.0.1:0/cb",
        "http://127.0.0.1:65536/cb",
        "http://127.0.0.1:123456/cb",
        "http://127.0.0.1:/cb",
        "http://127.0.0.1:80a/cb",
        "http://127.0.0.1:8080/cb/",
        "http://127.0.0.1:8080/cb2",
        "http://127.0.0.1:8080/other",
        "http://127.0.0.1:8080/",
        "http://127.0.0.1:8080",
        "http://127.0.0.1:8080/cb?x=1",
        "http://127.0.0.1:8080/CB",
        "http://127.0.0.1/cb/",
        "http://127.1/cb",
        "http://127.0.0.1.evil.example/cb",
        "http://127.0.0.1@evil.example/cb",
        "http://127.0.0.1:80@evil.example/cb",
        "http://127.0.0.1:80\\@evil/cb",
        "http://127.0.0.1:8080@evil.example/cb",
        "http://HTTP://127.0.0.1/cb",
        "HTTP://127.0.0.1/cb",
        "http://[::5:1]/cb",
        "http://[::1:5]/cb",
        "http://localhost/cb",
        "http://localhost:8080/cb",
        "http://127.0.0.1:8080/%63b",
        "http://127.0.0.1:8080/c%62",
        "http://127.0.0.1:8080/%2e/cb",
        "https://127.0.0.1:8080/cb",
    ] {
        assert!(!redirect_matches(&r, bad, false), "{} must not match", bad);
    }
    let v6 = reg(&["http://[::1]/cb"]);
    assert!(redirect_matches(&v6, "http://[::1]:9/cb", false));
    assert!(!redirect_matches(&v6, "http://[::1:5]/cb", false));
    assert!(!redirect_matches(&v6, "http://[::15]/cb", false));
    assert!(!redirect_matches(&v6, "http://[0:0:0:0:0:0:0:1]:9/cb", false));
}

#[test]
fn localhost_matches_only_when_the_client_allows_it_and_a_port_in_the_registration_pins_it() {
    let l = reg(&["http://localhost/cb"]);
    assert!(!redirect_matches(&l, "http://localhost:9/cb", false));
    assert!(redirect_matches(&l, "http://localhost:9/cb", true));
    let pinned = reg(&["http://127.0.0.1:8080/cb"]);
    assert!(redirect_matches(&pinned, "http://127.0.0.1:8080/cb", false));
    assert!(!redirect_matches(&pinned, "http://127.0.0.1:8081/cb", false));
}

#[test]
fn an_https_or_private_scheme_redirect_is_equal_byte_for_byte() {
    let r = reg(&["https://app.example.com/cb", "vscode://publisher.app/callback"]);
    assert!(redirect_matches(&r, "https://app.example.com/cb", false));
    assert!(redirect_matches(&r, "vscode://publisher.app/callback", false));
    for bad in ["https://app.example.com/cb/", "https://app.example.com/cb?x=1", "https://app.example.com:443/cb", "https://APP.example.com/cb", "https://app.example.com/CB", "https://app.example.com/cbx", "https://app.example.com/c", "https://app.example.com./cb", "https://app.example.com.evil.example/cb", "https://evil.example/https://app.example.com/cb", "vscode://publisher.app/callback/", "VSCODE://publisher.app/callback", "vscode://publisher.app/callback#x", "http://app.example.com/cb", ""] {
        assert!(!redirect_matches(&r, bad, false), "{:?} must not match", bad);
    }
}
