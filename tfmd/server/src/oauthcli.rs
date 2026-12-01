// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! `tfmd oauth ...`: signing in for apps (interface step V4).  `oauth on|off|status` turn it on and off (it is off as delivered and
//! refused without `public_url`); `oauth client add|list|show|update|disable|enable|rotate-secret|remove` register the apps that may
//! send a person to tfmd's sign-in page.  Local administration, like the other subcommands: root or the tfmd user, no admin mode.

use crate::admin::{actor, fail_or_usage, items_json, json_format, uerr, usage, Args};
use auth::jx;
use auth::oauth::{Client, ClientPatch, ClientSpec};
use text::json::Json;

const OAUTH_USAGE: &str = "Usage:
  tfmd oauth on | off | status      (signing in for apps; off as delivered; `on` needs the setting public_url)
  tfmd oauth client add NAME --auth none|secret --flows code,device [--redirect URI]... [--allow-localhost]
                        --db NAME[,NAME] [--audience api,mcp] [--scopes LIST] [--device-scopes LIST] [--people NAME,NAME]
  tfmd oauth client list | show NAME | disable NAME | enable NAME | remove NAME
  tfmd oauth client update NAME [--flows ..] [--redirect URI]... [--allow-localhost] [--db ..] [--audience ..] [--scopes ..] [--device-scopes ..] [--people ..]
  tfmd oauth client rotate-secret NAME [--overlap HOURS]   (the old secret ends at once; --overlap keeps it up to 72 hours)
A redirect URI is https://HOST/PATH, http://127.0.0.1/PATH or http://[::1]/PATH (the port is free), or a private scheme such as
vscode://publisher.app/callback; http://localhost/PATH only with --allow-localhost. --scopes is the most an app may ask for
(read, create, update, delete, run, deploy; read as delivered); --device-scopes the most a device may be given (read as delivered, never deploy).
A client with --auth secret is shown its secret once, now. --format json on list, show, add and rotate-secret.
Every subcommand takes [--data-dir DIR] [--key-file FILE].";

fn list_of(a: &Args, name: &str) -> Option<Vec<String>> {
    a.opts.get(name).map(|vals| vals.iter().flat_map(|v| v.split(',')).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
}

fn spec_of(a: &Args, name: &str) -> Result<ClientSpec, String> {
    let secret = match a.opt("auth") {
        Some("none") => false,
        Some("secret") => true,
        Some(o) => return Err(uerr(format!("--auth is none or secret, not {}", o))),
        None => return Err(uerr("--auth none|secret is required: a public app (a desktop or phone app, a browser app, an add-in, an MCP client) is none; a server-side application is secret")),
    };
    Ok(ClientSpec {
        name: name.to_string(),
        secret,
        flows: list_of(a, "flows").ok_or_else(|| uerr("--flows code, device, or code,device is required"))?,
        redirects: a.opts.get("redirect").cloned().unwrap_or_default(),
        allow_localhost: a.flag("allow-localhost"),
        dbs: list_of(a, "db").unwrap_or_default(),
        audiences: list_of(a, "audience").unwrap_or_else(|| vec!["api".to_string()]),
        scopes: list_of(a, "scopes").unwrap_or_default(),
        device_scopes: list_of(a, "device-scopes").unwrap_or_default(),
        people: list_of(a, "people").unwrap_or_default(),
    })
}

fn print_client(c: &Client, secret: Option<&str>, json: bool) {
    if json {
        let mut j = c.public_json();
        if let (Json::Obj(m), Some(s)) = (&mut j, secret) {
            m.push(("client_secret".to_string(), jx::s(s)));
        }
        oslayer::outln!("{}", j.to_text());
        return;
    }
    oslayer::outln!("client_id: {}", c.id);
    if let Some(s) = secret {
        oslayer::outln!("client_secret: {}", s);
    }
    oslayer::outln!("name: {}", c.name);
    oslayer::outln!("authentication: {}", if c.has_secret { "secret" } else { "none" });
    oslayer::outln!("flows: {}", c.flows.join(","));
    for r in &c.redirects {
        oslayer::outln!("redirect: {}", r);
    }
    oslayer::outln!("databases: {}", c.dbs.join(","));
    oslayer::outln!("audiences: {}", c.audiences.join(","));
    oslayer::outln!("scopes: {}", c.scopes.join(","));
    oslayer::outln!("device_scopes: {}", c.device_scopes.join(","));
    if !c.people.is_empty() {
        oslayer::outln!("people: {}", c.people.join(","));
    }
    oslayer::outln!("state: {}", if c.disabled { "disabled" } else { "enabled" });
}

/// The words a registration of a public device client prints (design section 2).
const DEVICE_WARNING: &str = "Warning: anyone can start a device sign-in with this client's id; people must only enter codes they started themselves.";

fn run_inner(a: &Args) -> Result<(), String> {
    let (sys, _) = crate::admin::open_system(a, false)?;
    let me = actor();
    match a.pos.first().map(String::as_str).unwrap_or("") {
        "on" | "off" => {
            let on = a.pos[0] == "on";
            if a.pos.len() > 1 {
                return Err(uerr("`oauth on` and `oauth off` take no argument"));
            }
            match sys.set_system_setting_value("oauth_enabled", settings::Value::Bool(on), &me, "local")? {
                Some(_) => oslayer::outln!("signing in for apps is {}", if on { "on" } else { "off" }),
                None => oslayer::outln!("signing in for apps was {} already", if on { "on" } else { "off" }),
            }
            if !on {
                oslayer::errln!("every app's token stops at once (403, gate oauth_enabled); `tfmd oauth on` brings them back within their lifetimes");
            }
        }
        "status" => {
            let on = sys.system_value("oauth_enabled").as_bool().unwrap_or(false);
            let url = sys.system_value("public_url").to_text();
            if json_format(a)? {
                oslayer::outln!("{}", jx::obj(vec![("enabled", jx::b(on)), ("public_url", if url.is_empty() { Json::Null } else { jx::s(&url) })]).to_text());
            } else {
                oslayer::outln!("oauth: {}", if on { "on" } else { "off" });
                oslayer::outln!("public_url: {}", if url.is_empty() { "(not set)" } else { &url });
            }
        }
        "client" => {
            let json = json_format(a)?;
            let name = a.pos.get(2).map(String::as_str);
            let need_name = || name.ok_or_else(|| uerr("name the client"));
            match a.pos.get(1).map(String::as_str).unwrap_or("") {
                "add" => {
                    let spec = spec_of(a, need_name()?)?;
                    let (c, secret) = sys.oauth_client_add(&spec, &me, "local")?;
                    print_client(&c, secret.as_deref(), json);
                    if c.has_secret {
                        oslayer::errln!("the secret is shown only now: store it where the application can read it");
                    } else if c.allows_flow("device") {
                        oslayer::errln!("{}", DEVICE_WARNING);
                    }
                    if c.allow_localhost {
                        oslayer::errln!("Warning: --allow-localhost accepts http://localhost, a name that can be re-pointed; 127.0.0.1 is the tighter choice.");
                    }
                }
                "list" => {
                    let all = sys.oauth_clients()?;
                    if json {
                        oslayer::outln!("{}", items_json(all.iter().map(|c| c.public_json()).collect()));
                    } else {
                        for c in all {
                            oslayer::outln!("{}\t{}\t{}\t{}\t{}\t{}", c.id, c.name, if c.has_secret { "secret" } else { "none" }, c.flows.join(","), c.dbs.join(","), if c.disabled { "disabled" } else { "enabled" });
                        }
                    }
                }
                "show" => {
                    let n = need_name()?;
                    let c = sys.oauth_client(n)?.ok_or_else(|| format!("There is no client {}. `tfmd oauth client list` shows them.", n))?;
                    print_client(&c, None, json);
                }
                "update" => {
                    let n = need_name()?;
                    let patch = ClientPatch {
                        flows: list_of(a, "flows"),
                        redirects: a.opts.get("redirect").cloned(),
                        allow_localhost: a.flag("allow-localhost").then_some(true),
                        dbs: list_of(a, "db"),
                        audiences: list_of(a, "audience"),
                        scopes: list_of(a, "scopes"),
                        device_scopes: list_of(a, "device-scopes"),
                        people: list_of(a, "people"),
                    };
                    let c = sys.oauth_client_update(n, &patch, &me, "local")?;
                    print_client(&c, None, json);
                }
                "disable" | "enable" => {
                    let n = need_name()?;
                    let off = a.pos[1] == "disable";
                    let c = sys.oauth_client_set_disabled(n, off, &me, "local")?;
                    oslayer::outln!("client {} is {}", c.name, if c.disabled { "disabled" } else { "enabled" });
                }
                "rotate-secret" => {
                    let n = need_name()?;
                    let overlap: u64 = match a.opt("overlap") {
                        Some(v) => v.parse().map_err(|_| uerr("--overlap is a number of hours, 0 to 72"))?,
                        None => 0,
                    };
                    let (c, secret) = sys.oauth_client_rotate_secret(n, overlap, &me, "local")?;
                    print_client(&c, Some(&secret), json);
                    oslayer::errln!("the new secret is shown only now; the old one {}", if overlap == 0 { "ended at once".to_string() } else { format!("works for {} more hours", overlap) });
                }
                "remove" => {
                    let n = need_name()?;
                    let count = sys.oauth_client_remove(n, &me, "local")?;
                    oslayer::outln!("client {} removed; {} authorizations deleted", n, count);
                }
                "" => return Err(uerr(format!("name what to do with the clients\n{}", OAUTH_USAGE))),
                other => return Err(uerr(format!("unknown subcommand {}\n{}", other, OAUTH_USAGE))),
            }
        }
        "" => return Err(uerr(format!("name what to do\n{}", OAUTH_USAGE))),
        other => return Err(uerr(format!("unknown subcommand {}\n{}", other, OAUTH_USAGE))),
    }
    Ok(())
}

pub fn run_oauth(raw: &[Vec<u8>]) -> i32 {
    match Args::parse(raw, &["data-dir", "key-file", "auth", "flows", "redirect", "db", "audience", "scopes", "device-scopes", "people", "overlap", "format"], &["allow-localhost"]) {
        Ok(a) => match run_inner(&a) {
            Ok(()) => 0,
            Err(m) => fail_or_usage("oauth", &m),
        },
        Err(m) => usage("oauth", &format!("{}\n{}", m, OAUTH_USAGE)),
    }
}
