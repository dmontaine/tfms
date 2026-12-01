// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Lists and paging, one rule everywhere (interface step V1, section 5): every list answer is
//! `{"items": [...], "next": "<opaque>" | null}` plus a `Link: <url>; rel="next"` header when there is a next page; the next page
//! is asked for with `?cursor=<next>&page_size=N`; `page_size` is 1 to 1,000, 100 when not given.  `limit` never pages: it only
//! caps an answer.  A cursor is opaque text (base64url of a payload only the route that made it reads).

use crate::err::{ApiError, ApiResult};
use crate::Ctx;
use auth::jx;
use http::Response;
use text::json::Json;

/// The page size when the request does not say.
pub const DEFAULT_PAGE_SIZE: usize = 100;
/// The largest page size, on every route.
pub const MAX_PAGE_SIZE: usize = 1000;

/// What a request asks of a list: the page size and the decoded cursor payload (None: the first page).
pub struct PageReq {
    pub size: usize,
    pub cursor: Option<String>,
}

/// Reads `page_size` and `cursor` from the query.  A bad page size or a cursor that is not base64url text is `request.invalid`.
pub fn page_req(ctx: &Ctx) -> ApiResult<PageReq> {
    let size = match ctx.req.query_param("page_size") {
        None => DEFAULT_PAGE_SIZE,
        Some(v) => v
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=MAX_PAGE_SIZE).contains(n))
            .ok_or_else(|| ApiError::bad(format!("The page_size must be a whole number from 1 to {}. Send one in that range.", MAX_PAGE_SIZE)))?,
    };
    let cursor = match ctx.req.query_param("cursor") {
        None => None,
        Some(c) if c.is_empty() => None,
        Some(c) => Some(decode_cursor(&c)?),
    };
    Ok(PageReq { size, cursor })
}

/// The opaque text for a cursor payload.
pub fn encode_cursor(payload: &str) -> String {
    text::encode::base64url_encode(payload.as_bytes())
}

/// The payload of an opaque cursor; a cursor that was not made by this server is `request.invalid`.
pub fn decode_cursor(c: &str) -> ApiResult<String> {
    let bad = || ApiError::bad("The cursor is not valid. Use the next value of the previous answer exactly as it was given.");
    let bytes = text::encode::base64url_decode(c).map_err(|_| bad())?;
    String::from_utf8(bytes).map_err(|_| bad())
}

impl PageReq {
    /// The offset an offset cursor (`o:N`) names, 0 for the first page.
    pub fn offset(&self) -> ApiResult<usize> {
        match &self.cursor {
            None => Ok(0),
            Some(c) => c.strip_prefix("o:").and_then(|n| n.parse().ok()).ok_or_else(|| ApiError::bad("The cursor is not valid for this list. Use the next value of the previous answer exactly as it was given.")),
        }
    }
}

/// The page of an in-memory list that the request names (an offset cursor): the items of the page and the payload of the next
/// cursor (None at the end).
pub fn slice<T>(req: &PageReq, all: Vec<T>) -> ApiResult<(Vec<T>, Option<String>)> {
    let start = req.offset()?;
    let total = all.len();
    let items: Vec<T> = all.into_iter().skip(start).take(req.size).collect();
    let end = start + items.len();
    Ok((items, if end < total { Some(format!("o:{}", end)) } else { None }))
}

/// The list answer: `{"items": [...], "next": ...}` and the `Link` header.  `next` is the PAYLOAD of the next cursor (it is
/// encoded here), None at the end.
pub fn respond(ctx: &Ctx, items: Vec<Json>, next: Option<String>) -> Response {
    respond_with(ctx, items, next, Vec::new())
}

/// As `respond`, with further members in the answer object (a route's own summary beside its list).
pub fn respond_with(ctx: &Ctx, items: Vec<Json>, next: Option<String>, extra: Vec<(&str, Json)>) -> Response {
    let next = next.map(|p| encode_cursor(&p));
    let mut members = vec![("items", Json::Arr(items)), ("next", next.as_deref().map_or(Json::Null, jx::s))];
    members.extend(extra);
    let mut r = Response::new(200).json(jx::obj(members).to_text());
    if let Some(n) = &next {
        r = r.header("Link", &format!("<{}>; rel=\"next\"", next_url(ctx, n)));
    }
    r
}

/// One CSV field (RFC 4180): quoted when it holds a comma, a quote or a line break.
pub(crate) fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// An in-memory list, paged by the request.
pub fn respond_list(ctx: &Ctx, all: Vec<Json>) -> ApiResult<Response> {
    let req = page_req(ctx)?;
    let (items, next) = slice(&req, all)?;
    Ok(respond(ctx, items, next))
}

/// The URL of the next page: this request's path and query with `cursor` set to `next` (and any earlier `cursor` dropped).
pub fn next_url(ctx: &Ctx, next: &str) -> String {
    let mut q: Vec<String> = ctx.req.query.split('&').filter(|p| !p.is_empty() && !p.starts_with("cursor=")).map(str::to_string).collect();
    q.push(format!("cursor={}", next));
    format!("{}?{}", ctx.req.path, q.join("&"))
}
