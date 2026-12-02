// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The texts the installer writes - the systemd unit and the Caddy snippet - and the small pure
//! checks around them (the domain name, the operating system, the import line in the main
//! Caddyfile). All pure: tested without touching a machine.

// Where things go (logical paths).
pub const SERVICE_USER: &str = "wmv";
pub const DATA_DIR: &str = "/var/lib/wmv";
pub const RUNTIME_DIR: &str = "/run/wmv";
pub const SOCKET: &str = "/run/wmv/wmv.sock";
pub const BINARY: &str = "/usr/local/bin/wmv";
pub const UNIT_PATH: &str = "/etc/systemd/system/wmv.service";
pub const CRED_DIR: &str = "/etc/credstore.encrypted";
pub const CRED_PATH: &str = "/etc/credstore.encrypted/wmv.master";
pub const CRED_NAME: &str = "wmv.master";
pub const CADDYFILE: &str = "/etc/caddy/Caddyfile";
pub const SNIPPET: &str = "/etc/caddy/wmv.caddy";
pub const IMPORT_LINE: &str = "import /etc/caddy/wmv.caddy";
pub const IMPORT_MARK: &str = "# added by wmv install; removed by wmv uninstall";
/// What an installation made under the product's first name ("tfmd") leaves: the installer REFUSES when it finds either, naming it
/// (no migration of an older install: none exists outside deleted test machines).
pub const OLD_DATA_DIR: &str = "/var/lib/tfmd";
pub const OLD_UNIT_PATH: &str = "/etc/systemd/system/tfmd.service";
/// The group Caddy runs as, which may connect to the socket (the distribution's caddy package makes it).
pub const PROXY_GROUP: &str = "caddy";
pub const FIRST_DATABASE: &str = "main";

/// Every directive of the unit's `[Service]` section, in the order written, with its value.
/// The tests check the file against this list, so a directive cannot be dropped by accident.
pub const SERVICE_DIRECTIVES: &[(&str, &str)] = &[
    ("Type", "exec"),
    ("User", "wmv"),
    ("Group", "wmv"),
    ("SupplementaryGroups", "caddy"),
    ("ExecStart", ""), // filled in by `unit`: the program path and its arguments
    ("ImportCredential", "wmv.master"),
    ("ImportCredential", "wmv.master.next"),
    ("RuntimeDirectory", "wmv"),
    ("RuntimeDirectoryMode", "0755"),
    ("Restart", "on-failure"),
    ("RestartSec", "5"),
    ("TimeoutStopSec", "30"),
    ("UMask", "0077"),
    // The hardening of design section 5.
    ("NoNewPrivileges", "yes"),
    ("ProtectSystem", "strict"),
    ("ProtectHome", "yes"),
    ("PrivateTmp", "yes"),
    ("ReadWritePaths", "/var/lib/wmv"),
    ("CapabilityBoundingSet", ""),
    ("AmbientCapabilities", ""),
    ("LimitMEMLOCK", "infinity"),
    ("RestrictAddressFamilies", "AF_UNIX AF_INET AF_INET6"),
    ("SystemCallFilter", "@system-service"),
    ("MemoryDenyWriteExecute", "yes"),
    // More of the same kind; none of them takes anything the server uses.
    ("PrivateDevices", "yes"),
    ("ProtectKernelTunables", "yes"),
    ("ProtectKernelModules", "yes"),
    ("ProtectKernelLogs", "yes"),
    ("ProtectControlGroups", "yes"),
    ("ProtectClock", "yes"),
    ("ProtectHostname", "yes"),
    ("ProtectProc", "invisible"),
    ("ProcSubset", "pid"),
    ("RestrictNamespaces", "yes"),
    ("RestrictRealtime", "yes"),
    ("RestrictSUIDSGID", "yes"),
    ("LockPersonality", "yes"),
    ("RemoveIPC", "yes"),
    ("SystemCallArchitectures", "native"),
    ("SystemCallErrorNumber", "EPERM"),
    ("LimitCORE", "0"),
    ("LimitNOFILE", "65536"),
    // Memory: see the comment in the unit text.
    ("MemoryHigh", "1536M"),
    ("MemoryMax", "2G"),
];

/// The text of `wmv.service`. `binary` is the program's path (a parameter so that a test can
/// point it at a file that exists, for `systemd-analyze verify`).
pub fn unit(binary: &str) -> String {
    let mut s = String::new();
    s.push_str("# wmv.service - written by `wmv install`; removed by `wmv uninstall`.\n");
    s.push_str("# Hardening: the process runs as the system user wmv with no capabilities, a read-only system,\n");
    s.push_str("# no home directories, a private /tmp and a system-call filter; it can write only /var/lib/wmv.\n");
    s.push_str("#\n");
    s.push_str("# Memory: a sign-in hashes the password with Argon2id, which uses 256 MiB for the moment it runs,\n");
    s.push_str("# and the server lets 4 hashes run at once: 1 GiB at worst, on top of the records in use. MemoryHigh\n");
    s.push_str("# (1.5 GiB) makes the kernel slow the service down and reclaim its page cache before it reaches\n");
    s.push_str("# MemoryMax (2 GiB), where it would be stopped. A machine with less than 2 GiB of memory simply\n");
    s.push_str("# never reaches the ceiling; hashes then wait their turn, they are not refused.\n");
    s.push_str("# LimitMEMLOCK: keys are held in locked memory that is never written to swap.\n");
    s.push_str("# The master key reaches the process through ImportCredential: systemd decrypts\n");
    s.push_str("# /etc/credstore.encrypted/wmv.master for this service alone and hands it over in a private in-memory\n");
    s.push_str("# directory ($CREDENTIALS_DIRECTORY). The second name, wmv.master.next, is a master key rotation's\n");
    s.push_str("# incoming key: it exists only while `wmv key rotate` runs (a credential that does not exist is\n");
    s.push_str("# skipped, the unit starts without it). A unit made before this needs both lines and `systemctl daemon-reload`.\n");
    s.push('\n');
    s.push_str("[Unit]\nDescription=WebMV - Web Multi-value Database\nAfter=network.target\n");
    s.push_str("# A start that keeps failing (3 tries in 60 seconds) is given up: the unit then stays `failed`, with the\n# reason in `journalctl -u wmv`, instead of restarting for ever.\n");
    s.push_str("StartLimitIntervalSec=60\nStartLimitBurst=3\n\n");
    s.push_str("[Service]\n");
    for (k, v) in SERVICE_DIRECTIVES {
        if *k == "ExecStart" {
            s.push_str(&format!("ExecStart={} serve --data-dir {} --socket {} --socket-group {}\n", binary, DATA_DIR, SOCKET, PROXY_GROUP));
        } else {
            s.push_str(&format!("{}={}\n", k, v));
        }
    }
    s.push_str("\n[Install]\nWantedBy=multi-user.target\n");
    s
}

/// True for a host name Caddy may be given as a site address: dotted labels of letters, digits and
/// hyphens, at least two labels, not an IP address. Anything else (spaces, braces, quotes, a colon
/// or a slash) is refused, so a name cannot add configuration.
pub fn valid_domain(d: &str) -> bool {
    if d.is_empty() || d.len() > 253 {
        return false;
    }
    let labels: Vec<&str> = d.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let ok = labels.iter().all(|l| {
        let b = l.as_bytes();
        !b.is_empty() && b.len() <= 63 && b[0] != b'-' && b[b.len() - 1] != b'-' && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
    });
    // The last label of a real name is not all digits (that would be an IPv4 address).
    ok && !labels[labels.len() - 1].bytes().all(|c| c.is_ascii_digit())
}

/// The site address and whether HSTS is sent, for a target.
pub enum Target {
    Domain(String),
    Local,
}

impl Target {
    pub fn address(&self) -> &str {
        match self {
            Target::Domain(d) => d,
            Target::Local => "localhost",
        }
    }

    pub fn url(&self) -> String {
        format!("https://{}/", self.address())
    }
}

/// The Caddy snippet. HSTS is left out for `--local`: a browser would remember it for `localhost`
/// and refuse every other plain-HTTP site the person runs there.
pub fn caddy_snippet(t: &Target) -> String {
    let mut s = String::new();
    s.push_str("# WebMV - written by `wmv install`; removed by `wmv uninstall`. Imported by the main Caddyfile.\n");
    s.push_str("# Caddy gets and renews the certificate and is the only way in from outside; WebMV itself\n");
    s.push_str("# listens only on a Unix socket that this proxy's group may use.\n");
    s.push_str(&format!("{} {{\n", t.address()));
    s.push_str("\theader {\n");
    if let Target::Domain(_) = t {
        s.push_str("\t\tStrict-Transport-Security \"max-age=31536000; includeSubDomains\"\n");
    }
    s.push_str("\t\tX-Content-Type-Options \"nosniff\"\n");
    s.push_str("\t\tReferrer-Policy \"no-referrer\"\n");
    s.push_str("\t\tX-Frame-Options \"DENY\"\n");
    s.push_str("\t\t?Content-Security-Policy \"frame-ancestors 'none'\"\n");
    s.push_str("\t\t-Server\n");
    s.push_str("\t}\n");
    s.push_str(&format!("\treverse_proxy unix/{}\n", SOCKET));
    s.push_str("}\n");
    s
}

/// The main Caddyfile with our import added; None when it imports the snippet already.
pub fn add_import(existing: Option<&str>) -> Option<String> {
    match existing {
        None => Some(format!("{}\n{}\n", IMPORT_MARK, IMPORT_LINE)),
        Some(t) => {
            if t.lines().any(|l| l.trim() == IMPORT_LINE) {
                return None;
            }
            let mut s = t.to_string();
            if !s.is_empty() && !s.ends_with('\n') {
                s.push('\n');
            }
            s.push_str(&format!("\n{}\n{}\n", IMPORT_MARK, IMPORT_LINE));
            Some(s)
        }
    }
}

/// The main Caddyfile without the lines `add_import` added.
pub fn remove_import(text: &str) -> String {
    let kept: Vec<&str> = text.lines().filter(|l| l.trim() != IMPORT_LINE && l.trim() != IMPORT_MARK).collect();
    let mut s = kept.join("\n");
    // Collapse the blank lines that preceded our block at the end.
    while s.ends_with("\n\n") {
        s.pop();
    }
    if !s.trim().is_empty() && !s.ends_with('\n') {
        s.push('\n');
    }
    if s.trim().is_empty() {
        s.clear();
    }
    s
}

/// True when the main Caddyfile already has a site block for this address (a line that begins with it).
pub fn defines_site(caddyfile: &str, address: &str) -> bool {
    caddyfile.lines().any(|l| {
        let l = l.trim_start();
        // Addresses are comma separated; the block opens with `{` or the line ends.
        let head = l.split('{').next().unwrap_or("");
        // Each comma-separated piece starts with an address; a directive such as
        // `reverse_proxy example.com` starts with its own name instead.
        !l.starts_with('#') && head.split(',').any(|piece| piece.split_whitespace().next().is_some_and(|a| a.eq_ignore_ascii_case(address)))
    })
}

/// A value of `/etc/os-release`.
fn os_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches(['"', '\'']).to_string())
    })
}

/// Ok with a description of a supported system, Err with why not. Supported: Ubuntu 26.04 and later.
pub fn check_os(os_release: &str) -> Result<String, String> {
    let id = os_value(os_release, "ID").unwrap_or_default();
    let ver = os_value(os_release, "VERSION_ID").unwrap_or_default();
    let mut parts = ver.split('.').map(|p| p.parse::<u32>().ok());
    let (major, minor) = (parts.next().flatten(), parts.next().flatten().unwrap_or(0));
    let name = format!("{} {}", id, ver);
    match (id.as_str(), major) {
        ("ubuntu", Some(m)) if (m, minor) >= (26, 4) => Ok(name),
        ("ubuntu", _) => Err(format!("this is {}: WebMV needs Ubuntu 26.04 or later", name)),
        _ => Err(format!("this system ({}) is not supported: WebMV installs on Ubuntu 26.04 or later", if id.is_empty() { "unknown" } else { &id })),
    }
}

/// True when the group file names the group.
pub fn group_exists(group_file: &str, name: &str) -> bool {
    group_file.lines().any(|l| l.split(':').next() == Some(name))
}

// ---- Caddy's own apt repository (server design section 5, step 5) ------------------------------

/// The one place the signing key is fetched from (by the system's curl or wget, never by WebMV itself).
pub const CADDY_KEY_URL: &str = "https://dl.cloudsmith.io/public/caddy/stable/gpg.key";
/// The key's primary-key fingerprint, pinned here: "Caddy Web Server", checked 23 Nov 2026 against
/// the repository and two public keyservers. Any other key stops the install.
pub const CADDY_KEY_FINGERPRINT: &str = "65760C51EDEA2017CEA2CA15155B6D79CA56EA34";
pub const CADDY_KEYRING: &str = "/usr/share/keyrings/caddy-stable-archive-keyring.gpg";
pub const CADDY_SOURCE: &str = "/etc/apt/sources.list.d/caddy-stable.sources";
/// What WebMV wrote of the repository, so that `uninstall --purge` removes only that.
pub const REPO_STATE_DIR: &str = "/etc/wmv";
pub const REPO_STATE: &str = "/etc/wmv/caddy-repository";
pub const CADDY_REPO_HOST: &str = "dl.cloudsmith.io";

/// The deb822 source file: binary packages only, signed by the pinned keyring and nothing else.
pub fn caddy_source() -> String {
    "Types: deb\nURIs: https://dl.cloudsmith.io/public/caddy/stable/deb/debian\nSuites: any-version\nComponents: main\nSigned-By: /usr/share/keyrings/caddy-stable-archive-keyring.gpg\n".to_string()
}

/// Checks the `gpg --show-keys --with-colons` listing of the downloaded key file: exactly one
/// primary key, and its fingerprint (the first `fpr` line after `pub`) is the pinned one.
pub fn check_key_listing(colons: &str) -> Result<(), String> {
    let mut primaries = 0;
    let mut fingerprint: Option<String> = None;
    let mut after_pub = false;
    for line in colons.lines() {
        let kind = line.split(':').next().unwrap_or("");
        match kind {
            "pub" => {
                primaries += 1;
                after_pub = primaries == 1;
            }
            "sub" | "sec" | "ssb" => after_pub = false,
            "fpr" if after_pub && fingerprint.is_none() => {
                fingerprint = line.split(':').nth(9).map(|s| s.to_ascii_uppercase());
            }
            _ => {}
        }
    }
    if primaries != 1 {
        return Err(format!(
            "the downloaded Caddy key file holds {} primary keys; exactly one, with the fingerprint {}, is expected. Nothing was changed",
            primaries, CADDY_KEY_FINGERPRINT
        ));
    }
    match fingerprint {
        Some(f) if f == CADDY_KEY_FINGERPRINT => Ok(()),
        Some(f) => Err(format!(
            "the key downloaded from {} has the fingerprint {} but WebMV expects {}. Nothing was changed",
            CADDY_KEY_URL, f, CADDY_KEY_FINGERPRINT
        )),
        None => Err(format!("the downloaded Caddy key has no fingerprint; WebMV expects {}. Nothing was changed", CADDY_KEY_FINGERPRINT)),
    }
}

/// True when `apt-cache policy caddy` shows the INSTALLED version coming from Caddy's repository.
pub fn caddy_installed_from_repository(policy: &str) -> bool {
    let mut in_installed = false;
    let mut found = false;
    for line in policy.lines() {
        if line.starts_with(" *** ") {
            in_installed = true;
        } else if line.starts_with("        ") {
            if in_installed && line.contains(CADDY_REPO_HOST) {
                found = true;
            }
        } else if line.starts_with("     ") {
            in_installed = false;
        }
    }
    found
}

/// The install state: which of the repository's two files WebMV itself wrote (`source`, `keyring`).
pub fn parse_repo_state(text: &str) -> (bool, bool) {
    (text.lines().any(|l| l == "source"), text.lines().any(|l| l == "keyring"))
}

pub fn repo_state_text(source: bool, keyring: bool) -> String {
    let mut s = String::from("# written by wmv install: the files of Caddy's apt repository that WebMV wrote itself\n");
    if source {
        s.push_str("source\n");
    }
    if keyring {
        s.push_str("keyring\n");
    }
    s
}
