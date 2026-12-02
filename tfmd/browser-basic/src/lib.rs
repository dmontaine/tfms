// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `browser-basic`: WebMV's BASIC engine as WebAssembly, for the form events that run in the page (a trial, 2 Dec 2026).
//!
//! The surface is a handful of C-ABI functions the page's loader calls (no `wasm-bindgen`): the page copies the program text and
//! the form's values (a JSON object) into the module's memory with `wmv_alloc`, calls `wmv_run`, reads the answer (JSON) from
//! `wmv_out_ptr()` / the returned length and frees what it allocated.  One event is one call: values in, changes out
//! (`basic_vm::browserhost::run_event`); the page applies the changes and the server checks everything again on save.

use basic_vm::browserhost::{diagnostics_json, run_event};
use std::sync::Mutex;
use text::json::{parse, Json};

static OUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// Space for the page to write into (`len` bytes); give it back with `wmv_free`.
#[no_mangle]
pub extern "C" fn wmv_alloc(len: usize) -> *mut u8 {
    let mut v: Vec<u8> = Vec::with_capacity(len.max(1));
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// `ptr` and `cap` are exactly what `wmv_alloc(cap)` gave.
#[no_mangle]
pub unsafe extern "C" fn wmv_free(ptr: *mut u8, cap: usize) {
    drop(Vec::from_raw_parts(ptr, 0, cap.max(1)));
}

/// Where the last answer is.
#[no_mangle]
pub extern "C" fn wmv_out_ptr() -> *const u8 {
    OUT.lock().map(|g| g.as_ptr()).unwrap_or(std::ptr::null())
}

fn answer(s: String) -> usize {
    let n = s.len();
    if let Ok(mut g) = OUT.lock() {
        *g = s.into_bytes();
    }
    n
}

unsafe fn text_at<'a>(ptr: *const u8, len: usize) -> &'a str {
    std::str::from_utf8(std::slice::from_raw_parts(ptr, len)).unwrap_or("")
}

/// The form's values from `{"name":"value", ...}` (numbers and booleans are taken as their text).
fn values_of(json: &str) -> Vec<(String, String)> {
    match parse(json) {
        Ok(Json::Obj(members)) => members
            .into_iter()
            .map(|(k, v)| {
                let t = match v {
                    Json::Str(s) | Json::Num(s) => s,
                    Json::Bool(b) => b.to_string(),
                    _ => String::new(),
                };
                (k, t)
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Check a program as a browser program: `{"errors":[...]}` (empty when it is one).  Returns the answer's length.
///
/// # Safety
/// The pointers are `len` readable bytes of the module's memory.
#[no_mangle]
pub unsafe extern "C" fn wmv_check(src: *const u8, src_len: usize) -> usize {
    let src = text_at(src, src_len);
    match basic_compile::browser::check("event.bas", src, &basic_compile::CompileOptions::default()) {
        Ok(_) => answer("{\"errors\":[]}".to_string()),
        Err(ds) => answer(diagnostics_json(&ds)),
    }
}

/// Run one event: the program text and the form's values (JSON) in, the changes (JSON) out.  `now` is `Date.now() / 1000`.
/// Returns the answer's length.
///
/// # Safety
/// The pointers are `len` readable bytes of the module's memory.
#[no_mangle]
pub unsafe extern "C" fn wmv_run(src: *const u8, src_len: usize, vals: *const u8, vals_len: usize, now: f64) -> usize {
    let src = text_at(src, src_len);
    let values = values_of(text_at(vals, vals_len));
    match run_event(src, &values, now as i64) {
        Ok(r) => answer(r.to_json()),
        Err(ds) => answer(diagnostics_json(&ds)),
    }
}
