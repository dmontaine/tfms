# The format-2 fixture (made 25 Nov 2026) - NEVER REGENERATE

The acceptance databases of backups **stage 0** (`modules/backup/brief.md`, "The fixtures": *"add a format-2 fixture made by the current
build (before your change), committed by the verifier, and test the move from it"*).  Made **once**, in one run, by
`verifier/make-format2-fixture.py` with the release build of commit **e8e042d** (data format 2, the last build before stage 0; its
SHA-256 is in `MANIFEST.json`), into an empty directory: **163 steps, 0 failed** (`MANIFEST.json` lists each).  The check that uses it is
`verifier/backup/e2e-stage0.py`.

A later build must never remake it: what it proves is that databases written by the format-2 build move to format 3 and read the same.

## How it was made - three stages

- **A. The format-1 fixture, moved by this build.**  A COPY of `fixtures/format1/` (its `system` and `main`; `blocker`, which is meant to
  refuse the move, is left out).  `main` refuses the move as it is (order O2 holds a time with three fraction digits), so the copy was
  first adjusted the way an administrator would and the storage checks `e2e-storage-s1..s5` do: O2's time and datetime rewritten **with the
  format-1 build of commit 38557ea** (only a format-1 build can open a format-1 database to change it; that is the one step not made by
  e8e042d - the maker takes that binary as its optional third argument and records its SHA-256).  Then `tfmd db migrate system` and `tfmd db
  migrate main` by e8e042d.
- **B. State made by this build on top**, through its command line and its API: the admin `kim` (second factor enrolled through the API,
  an admin password), the user `tom` (second factor enrolled with `tfmd user totp`), the service user `svc`; an equality (blind) index
  on the format-1-born encrypted field `CUSTOMERS.TAXID`; a new field (`ORDERS.PAID`, a catalog change); new records with an encrypted
  value (`C7`) and a group and a list (`O7`); edits (`C1`'s encrypted `TAXID`, `O1`, `O2`); a record written and deleted (`O8`); three
  tokens of `dev` (command line and API; every record scope, read only, one revoked); a system setting set at the command line and one through the
  API in admin mode.
- **C. `shop`, a database created by this build and never moved**: `ITEMS` (an encrypted `SKU` with an equality index, written, edited,
  two records sharing one value) and `SALES` (a ref, a date, a group, a list, a sequential id, a record written and deleted); a deployed
  and promoted version with a **form whose row scope and rule compare two fields** (`SHIPPED < ORDERED`, `SHIPPED >= ORDERED`), **two
  saved queries comparing two fields** (one as a sentence, one as a `where_fixed` tree) and an app with an audience; database settings; the
  service user's two tokens (730 days).

## What it holds

- `data/` - `system`, `main` and `shop` in format 2 as this build left them (data, key, audit, archive and lock files), and
  `data/main.format1/`, `data/system.format1/`: the four **format-1** files of each as this build kept them when it moved them (main's
  are the ADJUSTED ones) - the stage-0 check moves those from format 1 through 2 to 3 in one `migrate`.
- `master.hex` - the format-1 fixture's **made-up test master key**; it protects nothing real.
- `MANIFEST.json` - every step (ok / failed), and **the made-up credentials a later check needs**: the sign-in passwords, the admin
  passwords, the second-factor secrets of `kim` and `tom`, the text, id, scopes and expiry of every token made here, the plaintexts of the
  encrypted values, and each audit chain's length and head at the end (and right after the move from format 1).
- `truth/` - **the independent record, taken at the very end through the build's own outputs**: `dump-DB-FILE.txt` and
  `dump-DB-catalog.txt` (`tfmd dump`), `catalog-DB.json` (`catalog show`), `settings-export.json`, `user-list.txt`, `token-list.txt`,
  `audit-verify-DB.txt` (the last opens of all), and `api.json`: every recorded API request with who asked and the answer - every record
  of every file as the API shows it to the admin `kim` (encrypted fields masked) and to `dev` (who holds the decrypt grants), the record
  ETags (kept apart), twelve queries (equality on the encrypted indexed fields, with the plan that uses the blind index; field against field;
  a ref, a group, a list; an ISO date), the two saved queries and the form run through the app as `tom`, eight record histories, the
  deployments, trust, settings, people and tokens.
- `stageA/` - what this build said of `main` right after ITS move from format 1 (dumps, `catalog show`, `audit verify`).
- `format1-adjusted/` - the format-1 build's dumps of the adjusted `main` before any move.
- `SHA256SUMS` - of every file here but itself (the maker wrote it; this README's line was added when the README was written).

## Not in it (planned, then dropped or not possible - none of it faked)

- A new deployment in `main`: its live version holds a program with a dotted name (`order.total`), which this build no longer accepts in a
  new deploy, so a new version could not carry it; `main`'s deployments, trust and job are as format 1 left them, and the stored
  field-against-field conditions are in `shop`.
- A way to sign in as the format-1 admin `ann` (her second-factor secret was never kept) and the texts of the format-1 tokens `reader` and
  `agent` (never recorded; they expire 2026-12-24).  The second factors and tokens a check can use are the ones made here.
- A saved (permanent) select list, a bulk plan or undo, a job, an agent's approval and AI-helper state made by this build (the format-1
  ones that survive its move are carried; the format-1 bulk undo was expired by that move).
- `blocker`.

## Good until

The people's tokens made here expire **2027-11-25**, the service user's **2028-11-24** (the longest this build allows: 365 and 730
days).  After that a check must skip "a token made before the move still authenticates" - the passwords and second factors do not expire.

To use it, copy `data/` and `master.hex` to a scratch place first - opening it changes it - and make the copies mode 0600 / 0700 (git
keeps no modes; a key file others can read is refused).
