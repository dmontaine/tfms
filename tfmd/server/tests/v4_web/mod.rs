// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! A small "browser" and "app" for the V4 tests: cookies, forms (the page's own hidden fields are read back, as a browser would send
//! them), PKCE, and the token endpoint.  Every client here is made up and talks to the test server's socket.
#![allow(dead_code)]

use crate::common::*;
use auth::jx::Get;
use auth::oauth::{Client as OClient, ClientSpec};
use text::json::Json;

pub const ISSUER: &str = "https://tfmd.example.com";
pub const VERIFIER: &str = "aaaaaaaaaabbbbbbbbbbccccccccccddddddddddeeeeeeeeee";

pub fn challenge_of(verifier: &str) -> String {
    text::encode::base64url_encode(&crypto::sha256(verifier.as_bytes()))
}

pub fn pct(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{:02X}", b));
        }
    }
    o
}

pub fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", pct(k), pct(v))).collect::<Vec<_>>().join("&")
}

/// Turns on signing in for apps with the issuer.
pub fn turn_on(env: &Env) {
    env.sys().set_system_setting("public_url", ISSUER, "test", "local").unwrap();
    env.sys().set_system_setting("oauth_enabled", "true", "test", "local").unwrap();
}

/// Everything a database needs so a developer may sign an app in: the person's api flag and the database's switch, and for an agent the ai ones.
pub fn open_gates(env: &Env, user: &str, db: &str) {
    env.api_on(user, db);
    env.sys().set_ai(user, true, "test").unwrap();
    env.sys().set_ai_enabled(db, true, "test", "local").unwrap();
}

pub fn spec(name: &str) -> ClientSpec {
    ClientSpec {
        name: name.to_string(),
        secret: false,
        flows: vec!["code".to_string()],
        redirects: vec!["http://127.0.0.1/cb".to_string()],
        dbs: vec!["main".to_string()],
        audiences: vec!["api".to_string()],
        scopes: vec!["read".to_string(), "create".to_string(), "update".to_string()],
        ..ClientSpec::default()
    }
}

pub fn add_client(env: &Env, s: ClientSpec) -> (OClient, Option<String>) {
    env.sys().oauth_client_add(&s, "test", "local").unwrap()
}

/// The hidden and visible inputs of a page, as a browser would send them: (name, value).
pub fn inputs(html: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("<input ") {
        let tag_end = rest[i..].find('>').map(|e| i + e).unwrap_or(rest.len());
        let tag = &rest[i..tag_end];
        let attr = |n: &str| -> Option<String> {
            let k = format!("{}=\"", n);
            let s = tag.find(&k)? + k.len();
            let e = tag[s..].find('"')? + s;
            Some(unescape(&tag[s..e]))
        };
        if let Some(n) = attr("name") {
            out.push((n, attr("value").unwrap_or_default()));
        }
        rest = &rest[tag_end..];
    }
    out
}

pub fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// The pairs of a query string, decoded.
pub fn query_of(url: &str) -> Vec<(String, String)> {
    let q = url.split_once('?').map(|x| x.1).unwrap_or("");
    http::parse_query(q)
}

pub fn q<'a>(v: &'a [(String, String)], k: &str) -> Option<&'a str> {
    v.iter().find(|(n, _)| n == k).map(|(_, x)| x.as_str())
}

/// A browser: a cookie, and requests made as one makes them (Host and Origin of the site).
pub struct Web {
    pub sock: std::path::PathBuf,
    pub cookie: Option<String>,
}

impl Web {
    pub fn new(env: &Env) -> Web {
        Web { sock: env.sock.clone(), cookie: None }
    }

    pub fn request(&self, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&str>) -> Resp {
        let mut req = format!("{} {} HTTP/1.1\r\nHost: tfmd.example.com\r\nConnection: close\r\n", method, path);
        if let Some(c) = &self.cookie {
            req.push_str(&format!("Cookie: __Host-tfmd={}\r\n", c));
        }
        for (k, v) in headers {
            req.push_str(&format!("{}: {}\r\n", k, v));
        }
        match body {
            Some(b) => req.push_str(&format!("Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{}", b.len(), b)),
            None => req.push_str("\r\n"),
        }
        raw(&self.sock, req.as_bytes())
    }

    /// A GET of a path, or of an address on the site (the Location of a redirect is absolute: the site's own part is cut off).
    pub fn get(&self, path: &str) -> Resp {
        self.request("GET", path.strip_prefix(ISSUER).unwrap_or(path), &[], None)
    }

    /// A form post from tfmd's own page (it carries the site's Origin).
    pub fn post(&self, path: &str, pairs: &[(&str, &str)]) -> Resp {
        self.request("POST", path, &[("Origin", ISSUER)], Some(&form(pairs)))
    }

    pub fn post_with_origin(&self, path: &str, origin: Option<&str>, pairs: &[(&str, &str)]) -> Resp {
        match origin {
            Some(o) => self.request("POST", path, &[("Origin", o)], Some(&form(pairs))),
            None => self.request("POST", path, &[], Some(&form(pairs))),
        }
    }

    /// Takes the cookie a response sets.
    pub fn keep_cookie(&mut self, r: &Resp) {
        if let Some(sc) = r.header("set-cookie") {
            self.cookie = Some(sc.split(';').next().unwrap().split_once('=').unwrap().1.to_string());
        }
    }

    /// Signs the person in on the sign-in page of a request (the form of the page is posted as the browser would), keeps the cookie.
    pub fn sign_in_page(&mut self, page: &Resp, name: &str, password: &str) -> Resp {
        // only the sign-in form's own fields (the page may hold a Continue form before it)
        let html = page.text();
        let from = html.find("/oauth/signin\"").or_else(|| html.find("/device/signin\"")).unwrap_or(0);
        let mut f = inputs(&html[from..]);
        f.retain(|(k, _)| k != "name" && k != "password" && k != "code");
        let mut pairs: Vec<(&str, &str)> = f.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        pairs.push(("name", name));
        pairs.push(("password", password));
        let action = if page.text().contains("/device/signin") { "/device/signin" } else { "/oauth/signin" };
        let r = self.post(action, &pairs);
        self.keep_cookie(&r);
        r
    }
}

/// The request an app sends the browser to.
pub fn authorize_path(client: &str, redirect: &str, extra: &[(&str, &str)]) -> String {
    let ch = challenge_of(VERIFIER);
    let mut p: Vec<(&str, &str)> = vec![("response_type", "code"), ("client_id", client), ("redirect_uri", redirect), ("code_challenge", &ch), ("code_challenge_method", "S256"), ("state", "st-1")];
    for (k, v) in extra {
        p.retain(|(n, _)| n != k);
        p.push((k, v));
    }
    format!("/oauth/authorize?{}", form(&p))
}

/// Walks the person through sign-in and consent as a browser does; returns the redirect's Location (which carries the code).
pub fn consent(env: &Env, web: &mut Web, user: &str, path: &str, decision: &str, scopes: &[&str]) -> Resp {
    let _ = env;
    let mut page = web.get(path);
    if page.status == 200 && page.text().contains("name=\"password\"") {
        let r = web.sign_in_page(&page, user, PW);
        assert_eq!(r.status, 303, "{}", r.text());
        page = web.get(r.header("location").unwrap());
    }
    assert_eq!(page.status, 200, "{}", page.text());
    let f = inputs(&page.text());
    let mut pairs: Vec<(&str, &str)> = f.iter().filter(|(k, _)| k != "scope").map(|(k, v)| (k.as_str(), v.as_str())).collect();
    for s in scopes {
        pairs.push(("scope", s));
    }
    pairs.push(("decision", decision));
    web.post("/oauth/consent", &pairs)
}

pub fn code_of(r: &Resp) -> String {
    assert_eq!(r.status, 303, "{}", r.text());
    let loc = r.header("location").unwrap();
    let qv = query_of(loc);
    q(&qv, "code").unwrap_or_else(|| panic!("no code in {}", loc)).to_string()
}

/// The token endpoint, as an app calls it.
pub fn token(env: &Env, pairs: &[(&str, &str)], headers: &[(&str, &str)]) -> Resp {
    let web = Web::new(env);
    web.request("POST", "/oauth/token", headers, Some(&form(pairs)))
}

pub fn redeem(env: &Env, client: &str, code: &str, redirect: &str) -> Resp {
    token(env, &[("grant_type", "authorization_code"), ("client_id", client), ("code", code), ("redirect_uri", redirect), ("code_verifier", VERIFIER)], &[])
}

pub fn bearer(env: &Env, access: &str) -> Client {
    let mut c = env.client();
    c.bearer = Some(access.to_string());
    c
}

pub fn str_of<'a>(j: &'a Json, k: &str) -> &'a str {
    j.str(k).unwrap_or_else(|| panic!("no {} in {:?}", k, j))
}
