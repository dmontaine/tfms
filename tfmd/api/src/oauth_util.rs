// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Small shared parts of the OAuth endpoints: HTML and URL escaping, the RFC 6749 JSON error, the page frame (its own content
//! security policy: a style, no script, no framing), reading a query or a form with a repeated parameter noticed, the `Origin` check,
//! the cookie session of a request and the audit entry of an OAuth event.

use crate::sessions::ApiSession;
use crate::{Api, COOKIE};
use auth::jx;
use auth::{Note, User};
use http::{Request, Response};
use journal::audit::{Action, Outcome};
use std::sync::Arc;

/// The policy of every page: its own style, no script, no framing, no base, nothing fetched from elsewhere.
pub(crate) const PAGE_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; base-uri 'none'; frame-ancestors 'none'";

/// Escapes text for HTML (text and attribute values).
pub(crate) fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

/// Percent-encodes a query or form value (everything but the unreserved characters).
pub(crate) fn pct(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{:02X}", b));
        }
    }
    o
}

/// A page: a frame around `body`, with the headers every OAuth page carries (no cache, no referrer, no framing).
pub(crate) fn page(status: u16, title: &str, body: &str) -> Response {
    let html = format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><meta name=\"referrer\" content=\"no-referrer\"><title>{t} - tfmd</title>\
<style>:root{{color-scheme:light dark}}body{{font:16px/1.5 system-ui,sans-serif;max-width:34rem;margin:2rem auto;padding:0 1rem}}h1{{font-size:1.4rem}}label{{display:block;margin:.6rem 0}}input[type=text],input[type=password],select{{width:100%;padding:.4rem;box-sizing:border-box}}button{{padding:.5rem 1rem;margin:.5rem .5rem .5rem 0;font:inherit}}.err{{border-left:4px solid #b00;padding:.2rem .8rem}}.gate{{border-left:4px solid #c70;padding:.2rem .8rem}}.who{{color:#555}}code{{font-family:ui-monospace,monospace}}</style></head><body><main><h1>{t}</h1>{b}</main></body></html>\n",
        t = esc(title),
        b = body
    );
    Response::new(status)
        .bytes("text/html; charset=utf-8", html.into_bytes())
        .header("Cache-Control", "no-store")
        .header("Pragma", "no-cache")
        .header("Referrer-Policy", "no-referrer")
        .header("X-Frame-Options", "DENY")
        .header("Content-Security-Policy", PAGE_CSP)
}

/// An error page for what is wrong before there is anyone to send back to (a bad client or redirect URI): never a redirect.
pub(crate) fn error_page(status: u16, what: &str) -> Response {
    page(status, "This sign-in cannot go on", &format!("<div class=\"err\"><p>{}</p></div><p>Nothing was sent anywhere. Close this page and tell the app's maker or an administrator.</p>", esc(what)))
}

/// The answer of an OAuth endpoint: RFC 6749's JSON error (`error`, `error_description`, `error_uri`), never cached.
pub(crate) fn json_error(api: &Api, status: u16, code: &str, description: &str) -> Response {
    let uri = format!("{}/api/v1/problems", crate::oauth::public_url(api));
    let body = jx::obj(vec![("error", jx::s(code)), ("error_description", jx::s(description)), ("error_uri", jx::s(&uri))]);
    no_store(Response::new(status).json(body.to_text()))
}

/// The headers of every OAuth answer that carries a credential or a decision.
pub(crate) fn no_store(r: Response) -> Response {
    r.header("Cache-Control", "no-store").header("Pragma", "no-cache").header("Referrer-Policy", "no-referrer")
}

/// The pairs of a query or a form, and the first name that occurs twice (None when none does).
pub(crate) fn pairs(raw: &str) -> (Vec<(String, String)>, Option<String>) {
    let v = http::parse_query(raw);
    let mut dup = None;
    for (i, (k, _)) in v.iter().enumerate() {
        if dup.is_none() && v[..i].iter().any(|(j, _)| j == k) {
            dup = Some(k.clone());
        }
    }
    (v, dup)
}

/// The first name that occurs twice, other than `allowed` (the scope checkboxes of a form may repeat).
pub(crate) fn dup_except(v: &[(String, String)], allowed: &str) -> Option<String> {
    v.iter().enumerate().find(|(i, (k, _))| k != allowed && v[..*i].iter().any(|(j, _)| j == k)).map(|(_, (k, _))| k.clone())
}

/// A parameter's value; a parameter sent without a value is treated as omitted (RFC 6749 3.1).
pub(crate) fn get<'a>(v: &'a [(String, String)], k: &str) -> Option<&'a str> {
    v.iter().find(|(n, _)| n == k).map(|(_, x)| x.as_str()).filter(|x| !x.is_empty())
}

/// The body of a form post as pairs; None unless it is `application/x-www-form-urlencoded` UTF-8.
pub(crate) fn form_body(req: &Request) -> Option<String> {
    let ct = req.header("content-type").unwrap_or("").to_ascii_lowercase();
    if !ct.starts_with("application/x-www-form-urlencoded") {
        return None;
    }
    String::from_utf8(req.body.clone()).ok()
}

/// Whether the request's `Origin` is exactly the public URL's origin.  Missing is refused: a form posted from tfmd's own page
/// always carries it.
pub(crate) fn origin_ok(req: &Request, issuer: &str) -> bool {
    req.header("origin") == Some(issuer)
}

/// The cookie session of a request (a person signed in the ordinary way), with the person, when it is whole: no step still owed.
pub(crate) fn session_of(api: &Api, req: &Request) -> Option<(String, Arc<ApiSession>, User)> {
    let id = req.header("cookie")?.split(';').filter_map(|p| p.trim().split_once('=')).find(|(k, _)| *k == COOKIE).map(|(_, v)| v.to_string())?;
    let now = Api::now();
    let s = api.sessions.find(&id, now)?;
    let u = api.sys.user(&s.user).ok()??;
    if matches!(u.state, auth::State::Locked | auth::State::Removed) || u.locked_until > now {
        return None;
    }
    if !s.pending.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
        return None;
    }
    Some((id, s, u))
}

/// An audit entry of an OAuth event: the event, the person, the client and the request id - never a code, a token or a secret.
#[allow(clippy::too_many_arguments)]
pub(crate) fn audit(api: &Api, actor: &str, addr: &str, outcome: Outcome, event: &str, user: &str, client: &str, req_id: &str, text: &str) {
    // a reader finds the entry by its words, the person, the client (id and name) and the request id
    let name = api.sys.oauth_client_by_id(client).ok().flatten().map(|c| c.name).unwrap_or_default();
    let full = format!("oauth {}: {} (person {}, client {} {}, request {})", event.replace('_', " "), text, user, name, client, req_id);
    let note = Note::new(&format!("oauth.{}", event), full).s("oauth", event).s("user", user).s("client", client).s("client_name", &name).s("request_id", req_id);
    let _ = api.sys.audit_note(actor, addr, Action::SignIn, outcome, if client.is_empty() { user } else { client }, &note);
}

/// The 303 to a redirect URI with the given parameters appended (the URI may already have a query).
pub(crate) fn redirect_to(uri: &str, params: &[(&str, &str)]) -> Response {
    let mut loc = uri.to_string();
    let mut sep = if uri.contains('?') { '&' } else { '?' };
    for (k, v) in params {
        loc.push(sep);
        sep = '&';
        loc.push_str(k);
        loc.push('=');
        loc.push_str(&pct(v));
    }
    no_store(Response::new(303).header("Location", &loc))
}

/// Sets of a request's URL-safe random value: `n` random bytes, base64url.
pub(crate) fn random_value(n: usize) -> String {
    auth::totp::b64_encode(&crypto::random_bytes(n))
}
