Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# Chapter 2. Installing and your first database

**Status: outline only.** This chapter is written after `tfmd install` has been tested on a real machine; the installer has been
rehearsed into a scratch directory only ([getting-started](../getting-started.md)). No command below has been run for the book, and
none is shown. Each heading lists what the section will say.

**Goal.** You have tfmd running, you can sign in to the studio with a second factor, and you know what the three roles are.

**What you need.** A machine to install on, `sudo`, and a web browser. The server runs on **Ubuntu 26.04 LTS or later, and on nothing
else**: there is no Debian or other Linux version. It is installed with `sudo tfmd install`. A package from tfmd's own apt repository
is planned but not yet published; until it is, you get the `tfmd` program by building it ([getting-started](../getting-started.md)).

## 2.1 What you are about to install

- One program, `tfmd`, and what `tfmd install` makes around it: a system user, a sealed master key, a hardened service, and Caddy for
  the certificates.
- Why a web server sits in front (TLS and certificates are Caddy's job) and that tfmd itself listens only on this machine.
- A first picture: the files a database is made of (`main.tfmd`, its key, its audit journal, its commit archive) and which of them
  you must never lose (the master key).

## 2.2 A first look without installing

- Build or get the program; `tfmd` with no arguments lists the subcommands.
- Make a scratch database in a private folder with `tfmd db create`, and say plainly that the master key beside the data is a
  convenience for trying things out, not for a real machine.
- Add the first user (`tfmd user add --admin --generate-password`) and show that the one-time password is shown once.
- Start the server for this machine only (`tfmd serve --no-socket --port 8080`) and check `/health`.
- **Try it:** the scratch database is the one used until the installer chapter part is tested.

## 2.3 The one-owner rule

- A database has one owner at a time. While the server runs, the command-line tools that open a database are refused, and what to
  use instead (the API and the studio); with the server stopped, the command line is available.
- Show the refusal message once, so the reader knows it when they meet it.

## 2.4 Installing for real

- `sudo tfmd install` as yourself, on Ubuntu 26.04 LTS or later: you become the first administrator (the installer reads
  `$SUDO_USER`; never `root`).
- The installer does not use Ubuntu's own `caddy` package, which is old; it adds Caddy's repository and checks its signing key.
- What the installer asks and what it does to the machine; what it will not overwrite; Caddy's own repository and its checked key.
- What `tfmd uninstall` keeps, and `--purge`.
- *To be run and shown on a real machine; not yet.*

## 2.5 Signing in to the studio

- The first sign-in: the one-time password, then a new password.
- The second factor (an authenticator app): the secret and the six-digit code.
- The separate **admin password**.
- A tour of the bar: Databases, Applications, Tokens, My access, and People, Activity, System (greyed until admin mode).
- Screenshots taken by a test from the running example.

## 2.6 The three roles

- **Admin**: the whole system, only in a timed admin mode, behind a second password and a code.
- **Developer**: per database; designs and writes.
- **User**: per database; uses what was written, through published applications.
- **Admin mode** in practice: enter, work, leave, and the clock.
- A word on tokens, which are for programs, are never admin, and expire.

## 2.7 Your first database: the bicycle shop

- Make the database `shop` and the first records of the example (a customer and an order), in the studio.
- End state of the chapter: a folder (the "shop at chapter 2") the reader can download.

## Coming from MV

- No accounts and no `LOGTO`: one database holds files; people have a role in it.
- No master account password: each admin signs in as themself and has two passwords and a second factor.

## Summary and exercises

To be written with the chapter.
