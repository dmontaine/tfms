// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Small helpers over `text::json::Json`.

use text::json::Json;

pub fn obj(items: Vec<(&str, Json)>) -> Json {
    Json::Obj(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

pub fn s(x: &str) -> Json {
    Json::Str(x.to_string())
}

pub fn n(x: u64) -> Json {
    Json::Num(x.to_string())
}

pub fn b(x: bool) -> Json {
    Json::Bool(x)
}

pub fn arr_s<'a>(items: impl IntoIterator<Item = &'a str>) -> Json {
    Json::Arr(items.into_iter().map(s).collect())
}

pub trait Get {
    fn get(&self, k: &str) -> Option<&Json>;
    fn str(&self, k: &str) -> Option<&str> {
        match self.get(k) {
            Some(Json::Str(s)) => Some(s),
            _ => None,
        }
    }
    fn boolean(&self, k: &str) -> Option<bool> {
        match self.get(k) {
            Some(Json::Bool(b)) => Some(*b),
            _ => None,
        }
    }
    fn num(&self, k: &str) -> Option<u64> {
        match self.get(k) {
            Some(Json::Num(n)) => n.parse().ok(),
            _ => None,
        }
    }
    fn strs(&self, k: &str) -> Option<Vec<String>> {
        match self.get(k) {
            Some(Json::Arr(a)) => a
                .iter()
                .map(|x| match x {
                    Json::Str(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => None,
        }
    }
}

impl Get for Json {
    fn get(&self, k: &str) -> Option<&Json> {
        match self {
            Json::Obj(items) => items.iter().find(|(key, _)| key == k).map(|(_, v)| v),
            _ => None,
        }
    }
}
