Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# The built-in AI helper

The helper is **inside** WebMV: the server calls an AI provider itself. Nothing is installed on a person's machine and no agent is
involved (outside agents are in [agents.md](agents.md)). It is **off as delivered**: no provider exists, no database uses one, and a
person needs the `ai` flag. It can ask the data in plain words, explain, and draft BASIC. It **never changes data, runs nothing the model
returned, and saves nothing**. This page says what it does, what is sent where, and how an administrator sets it up.

State of this page: built and tested against a fake provider written for the tests (OpenAI-compatible, Anthropic Messages and Ollama
shapes) on 127.0.0.1. It was **not** run against a real AI service, and the Caddy route below is **not written by the installer yet**.
Not built: drafting forms, reports and saved queries; the terminal panel; per-database content logging; a studio panel on every
page (the helper is its own page, linked from the bar on every page, and opens on the database you were last in).

## What a person can do

- **Ask the data**: "how many open orders over 500?" becomes a **query tree** ([query-tree.md](query-tree.md)), shown as its sentence
  (`COUNT ORDERS WHERE ...`). It does not run. The studio's **Run** sends the tree to `POST /dbs/{db}/query` as the person, a separate
  request under their grants; anything else may do the same. WebMV checks the tree with the same name resolution as a run (which reads no
  data) and sends the reason back to the model for a bounded number of rounds (the limit `check_rounds`); if it still fails the answer says
  `valid: false` and why.
- **Explain** an error code, a refusal, a query plan, a sentence or a field, from the catalog's descriptions. The answer is text.
- **Draft BASIC**: the model's program is checked with the compiler's checker (`basic check`); its errors go back to the model for up to
  `check_rounds` calls. The answer holds the code, the findings, whether it is clean, the rounds used and a line diff against the program
  you gave. **Saved: never.** You copy it and deploy it yourself.

A **preview** (`"preview": true`) shows exactly what would be sent - WebMV's instruction with the files and fields you may read, and your
words as typed - and the size. It sends nothing.

The helper acts **as the person**: it describes only the files and fields they may read (a field they may not decrypt is named, nothing
more), and it needs the raw-read right for the data features (a developer, or a user where `users_read_raw` is on) and the developer role
for BASIC.

## What is sent, and what never is

Sent, in this order: the system's **standing text**, the database's standing text, WebMV's instruction for the feature with its context
(the catalog's descriptions of what you may read; for BASIC, the program you gave), then your question exactly as typed. For a repair
round, the model's own earlier answer and the checker's findings follow.

**Never sent**: any record value (unless you paste it into your own question or material), the system database, keys, tokens, the audit
trail, other databases, server logs, a file you may not read. The tests plant a record value, a key and a token and look for them in
everything the provider received.

## The standing text

An administrator edits a **standing text**: a preface sent **first with every request**, before WebMV's own instruction and the question,
and **never shown to the people who ask** - not in the preview, not in the answer, not in the audit trail. The preview counts it in the
size. Two levels: the system's, and optionally one per database, sent after it.

- WebMV ships a default (what WebMV is, its query language and BASIC, that changes go through approval, answer for WebMV only). The
  administrator's text replaces it; "back to the default" restores it; the page says which is in use. An empty database text sends nothing.
- At most **4,000 characters**, in any language.
- **Refused when saved** if it holds anything shaped like a secret: an API key, token or private key, or a password assignment
  (`password = ...`, `api_key: ...`). The text goes to an outside service with every request. The refusal is an audit entry that says
  which kind and never holds the text. Prose that merely mentions passwords is accepted.
- Readable and editable only by an elevated admin (`GET`/`PUT`/`DELETE /api/v1/system/ai/standing`, `/api/v1/dbs/{db}/ai/standing`). Every change is an audit
  entry with the old and new length and a hash (BLAKE2b, hex) - not the text.
- Honest limit: the provider sees the text, and a model can be talked into repeating its instructions. Do not put anything in it you
  would not give that provider.

## Providers

An elevated admin adds a provider: a name, a **kind**, an address, a model, a key and two statements shown wherever it is chosen:
**where data is processed** and **its training terms**.

| Kind | Speaks | Default address |
|---|---|---|
| `openai` | OpenAI-compatible chat completions (DeepSeek, and any server speaking that API) | none: give it, for example `https://api.deepseek.com` |
| `anthropic` | the Anthropic Messages API (`x-api-key`) | `https://api.anthropic.com` |
| `ollama` | Ollama's chat endpoint, a model on this machine or network | `http://127.0.0.1:11434` |

WebMV fills in the two statements for DeepSeek, Anthropic, OpenAI and for a model on this machine or network; for any other service the
admin must write them (a provider is refused without them). DeepSeek's reads: processed and stored in the People's Republic of China,
may be used for training unless you opt out, not for health data, no business associate agreement. WebMV does not forbid it: it tells the
admin plainly and the admin chooses.

Where the data goes is also a **scope** worked out from the address: `machine` (loopback), `network` (a private address or a `.local`
name) or `internet`. Plain `http://` is allowed **only** to `machine` or `network`; anything on the internet must be `https://`.

**The key** is typed once, sealed under the master key in the system database (keyspace 26, `AI_PROVIDERS`; the key derived from the master key), and never
shown again: the pages say "a key is set, ending 1234". No route returns it, it is not in the audit trail or the log, and it goes only
to its provider. Replacing it replaces the sealed value; omitting `key` on a change keeps it; `"key": null` removes it. Removing a
provider deletes its key; a provider a database names cannot be removed.

### Reaching an https provider: the Caddy route

WebMV has no TLS of its own. A provider whose address is `https://` is reached **through the local Caddy**: WebMV speaks plain HTTP to a
**loopback-only listener** (the setting `egress_base`, delivered `http://127.0.0.1:8180`; it must be a plain http address on this machine
with no path) and Caddy makes the HTTPS connection with certificate checks. There is **one route per provider address**, a path that
names the provider's host: WebMV sends `POST {egress_base}/{host}{address path}{endpoint}` and Caddy strips `/{host}` and forwards. The
provider's page shows the exact route; for `https://api.deepseek.com`:

```
:8180 {
    bind 127.0.0.1
    handle_path /api.deepseek.com/* {
        reverse_proxy https://api.deepseek.com {
            header_up Host {upstream_hostport}
        }
    }
    respond 404
}
```

(The listener block is written once; each provider adds its `handle_path` block, with `host:port` in the path when the port is not 443.)
This is what the installer would write. **The installer does not write it yet**: until it does, add the route to the Caddyfile by hand
and reload Caddy. The key travels from webmv to Caddy over the loopback only. A provider on this machine or network is reached directly.

## Who may use it, and where

- A database turns the helper on and names its provider: `PATCH /dbs/{db}/ai/settings` `{"enabled":true,"provider":"deepseek"}`, an
  elevated admin's act, audited, **off as delivered**. (This is separate from `ai_enabled`, which is the agents' MCP switch.)
- A person needs the **`ai` flag** (set by an admin) and a grant in the database. `GET /dbs/{db}/ai` lists every reason the helper is not
  available, each as `{code, text}`: `ai.db_off`, `ai.person_off`, `ai.no_provider`, `ai.sensitive_refused`, `ai.no_key`. A request that is
  refused answers with the first reason: `403 permission.denied` for a closed switch (`reason: "gate"`, `gate: "ai_enabled"` for the
  database's, `gate: "ai"` for the person's) or for sensitive data (`reason: "sensitive"`), and `409 ai.not_available` with the member
  `why` (`ai.no_provider` or `ai.no_key`).
- **Sensitive data.** A database is sensitive when any of its files or fields is marked sensitive. It **refuses a provider that processes
  data outside this machine** (scope `network` or `internet`) with `403 permission.denied`, `reason: "sensitive"`, unless an elevated admin allows that provider
  for that database: `PATCH ... {"allow_outside": true}`. That is a **loosening** - the studio says what it means before it asks - and it
  is an audit entry. It holds only for the provider named at that moment: naming another ends it.

## Limits

Settings of the helper (`GET`/`PATCH /api/v1/system/ai/limits`), each with its delivered value and range. Over a limit the request is
refused with **`429 ai.limit`**, a `Retry-After` header and a member `limit` that names which limit it was, and an answer is never cut
off and passed as whole. (The audit trail keeps the finer outcome, `ai.limit_<name>`.)

| Limit (the `limit` member) | Delivered | Range | Meaning |
|---|---|---|---|
| `tokens_per_day` per person (UTC day) | 100,000 | 1 to 1,000,000,000 | `Retry-After` is the seconds to the next UTC midnight |
| `request_bytes` (the standing text counts) | 65,536 | 1,024 to 4 MiB | `Retry-After: 60` |
| `reply_bytes` | 65,536 | 1,024 to 4 MiB | `Retry-After: 60` |
| `timeout_seconds` | 30 | 1 to 300 | a provider that is too slow is a `429 ai.limit` too |
| `max_answer_tokens` | 1,024 | 16 to 32,768 | the provider stopped at the limit |
| `check_rounds` | 3 | 1 to 6 | not a refusal: the most model calls while a draft or query is checked |
| `egress_base` | `http://127.0.0.1:8180` | a loopback http address | `422 ai.invalid` |

Tokens are the provider's own count; when it gives none, about one per four bytes. A request is refused before it is sent when it
would pass the day's limit.

## The routes

| Route | Who | Does |
|---|---|---|
| `GET /system/ai/providers` | admin mode | `{items, next, limits}`: the providers (never a key: `key: {set, last4}`; each with `updated_at`), with each https provider's Caddy route, and the limits |
| `PUT /system/ai/providers/{provider}` | admin mode | add or replace: `{kind, address?, model, key?, processed?, training?}` |
| `DELETE /system/ai/providers/{provider}` | admin mode | remove it and its key (`404 ai.provider_not_found` for an unknown one) |
| `GET`, `PATCH /system/ai/limits` | admin mode | the limits |
| `GET`, `PUT`, `DELETE /system/ai/standing` | admin mode | the system's standing text `{text, custom, length, max_chars}` |
| `GET`, `PATCH /dbs/{db}/ai/settings` | admin mode | `{enabled, provider, sensitive, allow_outside, refused_for_sensitive}` |
| `GET`, `PUT`, `DELETE /dbs/{db}/ai/standing` | admin mode | the database's standing text |
| `GET /dbs/{db}/ai` | any role in the database | `{available, reasons, provider (with its terms), features, usage, limits}`; sends nothing |
| `POST /dbs/{db}/ai/ask` | raw-read right | `{question, preview?}` -> `{valid, tree, sentence, rounds, usage}` |
| `POST /dbs/{db}/ai/explain` | raw-read right | `{question, material?, preview?}` -> `{answer, usage}` |
| `POST /dbs/{db}/ai/basic` | developer | `{request, source?, name?, preview?}` -> `{code, clean, diagnostics, rounds, diff, saved:false, usage}` |

A token may call the three feature routes (they change nothing; scope `read`) and is subject to the same flag, switch and limits.
Provider failures are `502` with their own code (`ai.provider_unreachable`, `ai.provider_refused_key`, `ai.provider_busy`,
`ai.provider_error`) and never repeat what the provider said.

## The audit

Every helper request - refused or answered - is a system audit entry (`ai.request`): who (or the token), the database, the provider, the
feature, request and reply bytes, tokens, calls and the outcome (`ok` or the refusal's code). **Never the question, the answer or any
standing text.** Configuration changes are entries too: `ai.provider_set` (says "key set", never the key), `ai.provider_removed`,
`ai.limits_changed`, `ai.db_changed` (including the sensitive allowance), `ai.standing_changed` (lengths and hashes) and
`ai.standing_refused`. If an entry cannot be written the answer is withheld. An admin turning on content logging for a regulated site is
**not built**.

## In the studio

The bar has **AI helper** on every page: the person's panel (choose the database, then Ask the data, Explain or Draft BASIC, with
Preview and Send; the provider's "where data is processed" and "training terms" are shown above; a query is shown as its sentence with
a Run button; a draft shows the checker's findings and the diff). **AI helper administration** (admin mode, linked from the panel) has
the providers (with the Caddy route), the limits, the standing texts (system and per database, with the count and whether the default
is in use) and each database's switch, provider and the sensitive allowance. Every change is shown first as what will be sent, Cancel
the default; a key you type is never shown in that box.
