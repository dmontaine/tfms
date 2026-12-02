Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# Appendix B. New to a multivalue developer

WebMV uses a number of technologies that an older multivalue system did not need. You can use WebMV without knowing them well, but you
will meet their names, in a message, a setting or a page of the documentation. This appendix gives each in one line and says where to
learn it: a chapter of this book, or a reference page in [docs](../README.md).

Chapter numbers are those of the plan in [the book's README](README.md); a chapter that is not written yet is marked *coming* there,
and the reference page is the place to read until it is. A technology that is not built says so.

## The web: how a program talks to WebMV

| Technology | In one line | Where |
|---|---|---|
| **HTTP** | The way a browser or a program asks a server for something: a request (a verb such as `GET` or `PUT`, an address, a header or two) and an answer with a status code (`200` fine, `404` not there, `412` the record changed). WebMV's only door is an HTTP server. | Chapter 20; [api.md](../api.md) |
| **JSON** | A plain-text way to write lists and named values, for programs to exchange. A WebMV record is an object of named fields; a field with many values is a list. | Chapters 1 and 20; [api.md](../api.md) |
| **The API** | The set of addresses a program may call (`/api/v1/dbs/main/files/ORDERS/records/O1`). The studio in a browser, a BASIC program on the server and an AI agent all use it, and none has a way round it. | Chapter 20; [api.md](../api.md) |
| **A token** | A long secret, made for one person, one database and one level of rights, that a program sends instead of a password. It expires, is shown once, and is closed until an administrator turns it on. | Chapter 20; [getting-started.md](../getting-started.md); [security.md](../security.md) |
| **An ETag** | A short fingerprint of a record as it is stored. A program that saves a record says which fingerprint it read, and the save is refused if somebody changed the record meanwhile. It takes the place of a lock held while a person types. | Chapter 20; [api.md](../api.md) |
| **Server-Sent Events** | A connection that stays open, on which the server sends a line whenever a record you may read changes. | [api.md](../api.md) |
| **A command-line client such as `curl`** | A program that sends one HTTP request from a terminal. The reference pages use it for their examples. | Chapter 20; [getting-started.md](../getting-started.md) |

## Safe connections and signing in

| Technology | In one line | Where |
|---|---|---|
| **TLS** | The encryption of a connection (the `https` in an address, and the padlock). WebMV itself speaks plain HTTP to the machine only; TLS is added in front of it. | Chapter 2; [getting-started.md](../getting-started.md); [security.md](../security.md) |
| **Caddy** | A web server that holds the certificate, speaks TLS to the world and hands requests to WebMV on the same machine. `wmv install` sets it up. | Chapter 2; [getting-started.md](../getting-started.md) |
| **A second factor (TOTP)** | A six-digit code from an authenticator app on your phone, which changes every 30 seconds, asked for after the password. An administrator must have one. | Chapters 2 and 16; [security.md](../security.md) |
| **Admin mode** | A short time (15 minutes as delivered) in which an administrator, signed in as themself, uses administration rights after giving a second password and a code. | Chapter 16; [security.md](../security.md) |
| **Passkeys** | A way to sign in with a device you hold instead of a password. **Not built yet.** | [security.md](../security.md) |
| **Hashing a password (Argon2id)** | Keeping only a scrambled form of a password, which cannot be turned back. WebMV never stores a password and never writes one to a log. | [security.md](../security.md) |

## Text, dates and numbers

| Technology | In one line | Where |
|---|---|---|
| **Unicode and UTF-8** | One standard for the letters of every language, and its way to store them in bytes. `Zürich` is six characters, and `len` counts characters, not bytes. | Chapters 4 and 6; [importing-from-sd.md](../importing-from-sd.md) |
| **NFC** | A rule that gives a letter with an accent one spelling, so that `é` typed as one character and as `e` plus an accent is the same record id and the same text. | Chapters 4 and 6; [importing-from-sd.md](../importing-from-sd.md) |
| **Collation** | The order in which text sorts, set by a standard and not by the code of each character: `a` comes before `B`, and `é` next to `e`. | Chapters 4 and 6; [basic.md](../basic.md); [queries.md](../queries.md) |
| **UTC and time zones** | A moment is stored in UTC (a datetime ends in the world's common time) and shown in the time zone of the database or of the person. There is no local time stored. | Chapters 4 and 6; [catalog.md](../catalog.md); [scheduler.md](../scheduler.md) |
| **ISO 8601** | The written form of a date and time: `2026-11-24` and `2026-11-24T10:00:00Z`. WebMV shows and accepts it, and stores the digits (`20261124`). | Chapter 4; [catalog.md](../catalog.md) |
| **Exact decimals** | Numbers that do not carry a binary rounding error: `0.1 + 0.2` is `0.3`. Money is a number with a fixed number of places. | Chapter 6; [basic.md](../basic.md) |

## Safety of the data

| Technology | In one line | Where |
|---|---|---|
| **A transaction** | A group of reads and writes that is applied all together or not at all. | Chapters 7 and 20; [api.md](../api.md); [basic.md](../basic.md) |
| **Encryption at rest** | The database file is scrambled on disk, so that a copy of the file is of no use without the key. It is always on. | Chapter 16; [security.md](../security.md) |
| **Field encryption** | A second layer for chosen fields (a tax number, a diagnosis): only people granted the right to decrypt see them; everyone else sees `***`. | Chapter 16; [security.md](../security.md) |
| **A blind index** | A way to find a record by an encrypted value without the index holding anything readable: it keeps a keyed hash of each value. | Chapter 16; [security.md](../security.md) |
| **The key and the master key** | The secret that opens the database. The master key opens a small file for each database that holds that database's own key. | [security.md](../security.md); [getting-started.md](../getting-started.md) |
| **The audit chain** | A journal of every change and sign-in in which each entry holds a fingerprint of the one before it, so that an edit or a removal can be found with `wmv audit verify`. | Chapter 16; [security.md](../security.md) |
| **Roles and grants** | Three levels of person (admin, developer, user) and, for a database, the files and rights each may have. | Chapter 16; [security.md](../security.md) |

## Building and delivering programs

| Technology | In one line | Where |
|---|---|---|
| **git** | A tool that keeps every version of a set of files and lets you go back. A WebMV project is a folder of plain files, kept in git. | Chapter 15 |
| **Deploy and promote** | `wmv project deploy` checks a project and stores it as a candidate version; `wmv deployment promote` makes it the live one; rolling back is promoting an older one. | Chapter 15; [basic.md](../basic.md); [api.md](../api.md) |
| **Testing a program (`wmv basic test`)** | A program that checks another program's results, with a frozen clock and a database in memory, so it never touches real data. | Chapter 21; [basic.md](../basic.md) |
| **The language server** | A helper that lets a code editor (VS Code, Neovim, Emacs) underline a mistake in a BASIC program as you type, with the same checker as `wmv basic check`. | [editors.md](../editors.md) |
| **JSON Schema** | A description, in JSON, of what a record or a project file may hold. WebMV writes one for each file of the catalog, and for the project's forms and queries (`wmv schema`). | Chapter 15; [catalog.md](../catalog.md) |

## Working with AI

| Technology | In one line | Where |
|---|---|---|
| **An AI agent and MCP** | A program driven by an AI model that uses WebMV's tools through a standard (the Model Context Protocol). It is off until an administrator turns it on, reads by default, and a person must approve each change. | Chapter 14; [agents.md](../agents.md); [claude-code.md](../claude-code.md) |
| **The built-in AI helper** | A feature of the server that asks an AI provider, chosen by an administrator, to turn a question into a query or to draft BASIC. It never runs what it returns. | Chapter 14; [ai-helper.md](../ai-helper.md) |

## The machine it runs on

| Technology | In one line | Where |
|---|---|---|
| **systemd** | The part of a Linux system that starts programs and keeps them running. `wmv install` makes WebMV a service it manages, and seals the master key with `systemd-creds`. | Chapters 2 and 19; [getting-started.md](../getting-started.md) |
| **apt** | The package manager of Debian and Ubuntu. The installer uses it to add Caddy, and never overwrites a file it did not write. | Chapter 2; [getting-started.md](../getting-started.md) |
| **PDF and CUPS** | A report can be laid out on pages as a PDF, and sent to a printer through CUPS, the print system of Linux, on the same machine. Nothing prints until an administrator names a printer. | Chapter 11; [reports.md](../reports.md) |
| **A scheduler and a job** | A program that runs at a time you set, inside the server, as the person who made it; each run is kept. It replaces a phantom process and `cron`. | Chapter 17; [scheduler.md](../scheduler.md) |
| **Mail through the machine's mail system (SMTP)** | WebMV hands a message to the mail system on the same machine, which makes the encrypted connection to the outside. WebMV signs in to no mail server and holds no mail password. | [mail.md](../mail.md) |

*Back to [chapter 18, coming from multivalue](18-coming-from-multivalue.md), or to the guide
[WebMV for Multi-value Programmers](../webmv-for-multivalue-programmers.md).*
