// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Small helpers over the `text` crate's JSON value: building objects and reading members.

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
    fn get(&self, key: &str) -> Option<&Json>;
    fn str(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(Json::Str(v)) => Some(v),
            _ => None,
        }
    }
    fn num(&self, key: &str) -> Option<u64> {
        match self.get(key) {
            Some(Json::Num(v)) => v.parse().ok(),
            _ => None,
        }
    }
    fn boolean(&self, key: &str) -> Option<bool> {
        match self.get(key) {
            Some(Json::Bool(v)) => Some(*v),
            _ => None,
        }
    }
    fn arr(&self, key: &str) -> Option<&Vec<Json>> {
        match self.get(key) {
            Some(Json::Arr(v)) => Some(v),
            _ => None,
        }
    }
    fn object(&self, key: &str) -> Option<&Vec<(String, Json)>> {
        match self.get(key) {
            Some(Json::Obj(v)) => Some(v),
            _ => None,
        }
    }
}

impl Get for Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(v) => v.iter().find(|(k, _)| k == key).map(|(_, x)| x),
            _ => None,
        }
    }
}
