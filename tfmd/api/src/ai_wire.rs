// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! What is sent to a provider and what comes back, for the three kinds: Anthropic (Messages API),
//! OpenAI-compatible (chat completions: DeepSeek and any server speaking that API) and Ollama (its own
//! chat endpoint).  The order is one rule for all three: **the standing texts first**, then tfmd's own
//! instruction, then the conversation, whose first turn is the person's question exactly as typed.

use auth::jx::{self, Get};
use text::json::{self, Json};

/// One turn of the conversation.
#[derive(Clone, Debug)]
pub struct Turn {
    pub role: &'static str,
    pub content: String,
}

impl Turn {
    pub fn user(c: impl Into<String>) -> Turn {
        Turn { role: "user", content: c.into() }
    }
    pub fn assistant(c: impl Into<String>) -> Turn {
        Turn { role: "assistant", content: c.into() }
    }
}

/// Everything one request carries, in the order it is sent.
#[derive(Clone, Debug)]
pub struct Prompt {
    /// The system's standing text, then the database's (an empty one is not sent).
    pub standing: Vec<String>,
    /// tfmd's own instruction for the feature, with the context it needs.
    pub instruction: String,
    /// The conversation: the question first.
    pub turns: Vec<Turn>,
}

impl Prompt {
    /// The size in bytes of what is sent as text: the standing texts count.
    pub fn bytes(&self) -> usize {
        self.standing.iter().map(|s| s.len()).sum::<usize>() + self.instruction.len() + self.turns.iter().map(|t| t.content.len()).sum::<usize>()
    }

    /// An estimate of the tokens in it (about four bytes to a token).
    pub fn est_tokens(&self) -> u64 {
        (self.bytes() as u64).div_ceil(4)
    }
}

/// A provider's reply, read.
#[derive(Debug)]
pub struct Reply {
    pub text: String,
    pub tokens_in: u64,
    pub tokens_out: u64,
    /// The answer stopped because it reached the longest-answer limit: it is not whole.
    pub cut: bool,
}

/// The path (after the address's own) a kind's call goes to: `/v1/chat/completions`, `/v1/messages`, `/api/chat`.
pub fn endpoint(kind: &str, address_path: &str) -> String {
    let v1 = address_path.ends_with("/v1");
    match kind {
        "anthropic" => format!("{}/messages", if v1 { "" } else { "/v1" }),
        "ollama" => "/api/chat".to_string(),
        _ => format!("{}/chat/completions", if v1 { "" } else { "/v1" }),
    }
}

/// The headers a kind sends, with the key when there is one (the caller never logs them).
pub fn headers(kind: &str, key: Option<&str>) -> Vec<(String, String)> {
    let mut h = Vec::new();
    match kind {
        "anthropic" => {
            if let Some(k) = key {
                h.push(("x-api-key".to_string(), k.to_string()));
            }
            h.push(("anthropic-version".to_string(), "2023-06-01".to_string()));
        }
        _ => {
            if let Some(k) = key {
                h.push(("Authorization".to_string(), format!("Bearer {}", k)));
            }
        }
    }
    h
}

/// The request body.
pub fn body(kind: &str, model: &str, p: &Prompt, max_tokens: u64) -> String {
    let msg = |role: &str, c: &str| jx::obj(vec![("role", jx::s(role)), ("content", jx::s(c))]);
    match kind {
        "anthropic" => {
            let mut system: Vec<Json> = p.standing.iter().filter(|s| !s.is_empty()).map(|s| jx::obj(vec![("type", jx::s("text")), ("text", jx::s(s))])).collect();
            system.push(jx::obj(vec![("type", jx::s("text")), ("text", jx::s(&p.instruction))]));
            jx::obj(vec![
                ("model", jx::s(model)),
                ("max_tokens", jx::n(max_tokens)),
                ("system", Json::Arr(system)),
                ("messages", Json::Arr(p.turns.iter().map(|t| msg(t.role, &t.content)).collect())),
            ])
            .to_text()
        }
        _ => {
            let mut msgs: Vec<Json> = p.standing.iter().filter(|s| !s.is_empty()).map(|s| msg("system", s)).collect();
            msgs.push(msg("system", &p.instruction));
            msgs.extend(p.turns.iter().map(|t| msg(t.role, &t.content)));
            if kind == "ollama" {
                jx::obj(vec![("model", jx::s(model)), ("messages", Json::Arr(msgs)), ("stream", jx::b(false)), ("options", jx::obj(vec![("num_predict", jx::n(max_tokens))]))]).to_text()
            } else {
                jx::obj(vec![("model", jx::s(model)), ("max_tokens", jx::n(max_tokens)), ("stream", jx::b(false)), ("messages", Json::Arr(msgs))]).to_text()
            }
        }
    }
}

/// Reads a success reply; Err says in words why it could not be used (never with the provider's own text).
pub fn parse_reply(kind: &str, raw: &[u8]) -> Result<Reply, String> {
    let bad = || "the provider's answer was not in the form expected from its kind".to_string();
    let j = json::parse(std::str::from_utf8(raw).map_err(|_| bad())?).map_err(|_| bad())?;
    match kind {
        "anthropic" => {
            let parts = j.arr("content").ok_or_else(bad)?;
            let text: String = parts.iter().filter(|p| p.str("type") == Some("text")).filter_map(|p| p.str("text")).collect::<Vec<_>>().join("");
            let usage = j.get("usage");
            let n = |k: &str| usage.and_then(|u| u.num(k)).unwrap_or(0);
            Ok(Reply { text, tokens_in: n("input_tokens"), tokens_out: n("output_tokens"), cut: j.str("stop_reason") == Some("max_tokens") })
        }
        "ollama" => {
            let m = j.get("message").ok_or_else(bad)?;
            Ok(Reply { text: m.str("content").ok_or_else(bad)?.to_string(), tokens_in: j.num("prompt_eval_count").unwrap_or(0), tokens_out: j.num("eval_count").unwrap_or(0), cut: j.str("done_reason") == Some("length") })
        }
        _ => {
            let c = j.arr("choices").and_then(|c| c.first()).ok_or_else(bad)?;
            let text = c.get("message").and_then(|m| m.str("content")).ok_or_else(bad)?.to_string();
            let usage = j.get("usage");
            let n = |k: &str| usage.and_then(|u| u.num(k)).unwrap_or(0);
            Ok(Reply { text, tokens_in: n("prompt_tokens"), tokens_out: n("completion_tokens"), cut: c.str("finish_reason") == Some("length") })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt() -> Prompt {
        Prompt { standing: vec!["STANDING-SYSTEM".into(), "STANDING-DB".into()], instruction: "INSTRUCTION".into(), turns: vec![Turn::user("QUESTION")] }
    }

    #[test]
    fn the_standing_texts_come_first_in_every_kind() {
        for kind in ["openai", "ollama", "anthropic"] {
            let b = body(kind, "m", &prompt(), 100);
            let at = |s: &str| b.find(s).unwrap_or_else(|| panic!("{} lacks {}", kind, s));
            assert!(at("STANDING-SYSTEM") < at("STANDING-DB") && at("STANDING-DB") < at("INSTRUCTION") && at("INSTRUCTION") < at("QUESTION"), "{}: {}", kind, b);
        }
        assert_eq!(prompt().bytes(), "STANDING-SYSTEMSTANDING-DBINSTRUCTIONQUESTION".len());
    }

    #[test]
    fn endpoints_follow_the_address() {
        assert_eq!(endpoint("openai", ""), "/v1/chat/completions");
        assert_eq!(endpoint("openai", "/v1"), "/chat/completions");
        assert_eq!(endpoint("anthropic", ""), "/v1/messages");
        assert_eq!(endpoint("ollama", ""), "/api/chat");
    }

    #[test]
    fn replies_are_read_and_a_cut_one_is_marked() {
        let r = parse_reply("openai", br#"{"choices":[{"message":{"content":"hi"},"finish_reason":"length"}],"usage":{"prompt_tokens":3,"completion_tokens":4}}"#).unwrap();
        assert!(r.cut && r.text == "hi" && r.tokens_in == 3 && r.tokens_out == 4);
        let r = parse_reply("anthropic", br#"{"content":[{"type":"text","text":"a"},{"type":"text","text":"b"}],"stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":2}}"#).unwrap();
        assert!(!r.cut && r.text == "ab" && r.tokens_out == 2);
        assert!(parse_reply("ollama", b"{}").is_err());
    }
}
