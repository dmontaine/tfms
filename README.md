# WebMV - Web Multi-value Database

WebMV is a multivalue database rebuilt as though the idea had been thought of today, and made to be at home on the web: one
install, no tuning, no schema before data, readable BASIC for your own programs, one plain query language, an AI helper throughout,
and security switched on from the start.  It runs on Ubuntu 26.04 LTS and later.

## Why WebMV exists

In the words of its author, Donald Montaine:

> The goal is to make things better, cooperate, not compete.  The greater good, not individual enrichment.  WebMV is approachable,
> extensible, as few barriers to entry as possible, given to everyone for their improvements, ideas and vision, and designed for a
> future where the integration between human effort and AI capabilities is seamlessly enhanced.

So WebMV is free and open source under a permissive licence, it builds on other people's open work rather than duplicating it,
it serves the student and the hobbyist as well as the most regulated business, and everything a person can do in it an AI
agent can do through the same doors - with the person in charge.  Improvements, ideas and vision are welcome.

- **The documentation** is in [`docs/`](docs/README.md), with a book that teaches it from the beginning in [`docs/book/`](docs/book/).
- **The source** is a Rust workspace in [`tfmd/`](tfmd/) (the folder keeps its working name; it builds the program `wmv`); client libraries are in [`clients/`](clients/); a Claude Code plugin is in
  [`claude-plugin/`](claude-plugin/).

## Building

Needs Rust, the SQLCipher and libsodium development packages, `poppler-utils`, `fonts-noto-core` and Python 3, on Ubuntu 26.04 or
later.  Every outside Rust crate is vendored in `thirdparty/cargo-vendor`, so the build never reaches the network:

```
cd tfmd
cargo build --release
```

## Licence

- The source code and the binaries: the **BSD 2-Clause License** - see [`LICENSE`](LICENSE).
- The documentation (`docs/`) and the plugin's text: **CC BY-SA 4.0**.
- Third-party components and their licences: [`cleanroom/NOTICES.md`](cleanroom/NOTICES.md).  WebMV contains no GPL or other copyleft
  code.
