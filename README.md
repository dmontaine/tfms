# tfmd - The Free Multivalue Database

tfmd is a multivalue database rebuilt as though the idea had been thought of today: one install, no tuning, no schema before data,
web first with a terminal too, readable BASIC for your own programs, one plain query language, and security switched on from the
start.  It runs on Ubuntu 26.04 LTS and later.

- **The documentation** is in [`docs/`](docs/README.md), with a book that teaches it from the beginning in [`docs/book/`](docs/book/).
- **The source** is a Rust workspace in [`tfmd/`](tfmd/); client libraries are in [`clients/`](clients/); a Claude Code plugin is in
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
- Third-party components and their licences: [`cleanroom/NOTICES.md`](cleanroom/NOTICES.md).  tfmd contains no GPL or other copyleft
  code.
