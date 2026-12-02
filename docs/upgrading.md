Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# Upgrading: moving a database to a newer storage format

A WebMV database file carries a **storage format number**. This build writes **format 3**. A database made by an earlier build is in
format 1 or 2. Nothing is converted behind your back and nothing is lost: the first time a command (or `wmv serve`) opens an older
database, WebMV **moves** it - builds a new database beside the old one, checks it against the old one, keeps the old files, and
puts the new one in place (a database of format 1 moves to 3 in one move). This page says what that does, how to look before you leap,
and how to go back. `wmv db migrate [--dry-run] NAME` does the move ahead of the first open, `wmv db migrate --all` does every database
(the system database last), and when a move cannot be made the open is refused with the reasons and this command named.

**What format 3 is** (the move from format 2 changes only this): the **key file becomes version 2** - one file, sealed whole under
the master key, holding the database's `db_id`, its database key, its **field root** (stored now, as generation 1 = the root every
earlier build derived from the master key, so no encrypted value is sealed again and no key changes) and, in the system database's,
the token key, the second-factor seal key and the AI provider seal key (generation 1 = what they were derived as, so a token or a
second-factor sign-in made before the move still works after it); the **transaction archive starts a new file** whose header names the
database's `db_id` and the generation of its key (`db_id` is one recorded fact, kept in the data file, the key file and the archive, and
a difference between them refuses the open, naming the files); the kept answers of an `Idempotency-Key` and the operations of the
system database each have a keyspace of their own. The old files are kept, under their own names, in `NAME.format2/` (format 1:
`NAME.format1/`), and one audit entry records the move. The key file the move replaced is also kept as `NAME.key.prev` until the next
successful open. A build that is too old to know format 3 refuses the moved database (its format number and the archive's first bytes,
`TFMDWAL3` - a historical identifier kept so that existing data stays readable - are unknown to it); `wmv db undo-migrate NAME --from DIR` takes either directory.

**The API is a separate matter from the storage format.** The HTTP API moved to `/api/v1` in one clean break (paths,
the record shape, error codes, times and durations, scopes, the command-line words). A database does not need converting for it: stored
grants and tokens that still use the old rights and scopes are read as the new ones, and nothing stored is rewritten. A program or note
written for the old API is brought up to date with the old -> new lists in [changelog.md](changelog.md); a setting under its old name
of the first release is refused with the new name in the message, and the settings file of
`wmv settings export` uses the new names.

## What the move does

The move is made once per database (the system database `system` is a database too). It changes the format number and the
transaction archive, and it gives what is stored **its format-2 layout**:

- **One numbering for the fixed keyspaces, one kind of record in each.** The keyspaces below 40 hold a database's own records (the
  table below); a file and its indexes start at 40. Every file moves up by 24 keyspace numbers, with its records and its indexes.
  The mixed keyspaces of format 1 are taken apart: the programs' keyspace (7) held sources, project files, deployment records,
  trusts, jobs, job runs, audiences, saved views, the app key and the bulk records, and each now has its own (the app key is derived
now, see "Keys and encrypted values"); saved select lists
  are a header and chunks in two; the system database's tokens, agent approvals and AI helper records are separated.
- **One `file/1` record per file** replaces the catalog row and the definition ([catalog.md](catalog.md)). Positions, field ids and
  groups are kept. **Aliases are not carried** (they are listed, below). A field id and a position are never given twice from now on.
- **A saved select list's name holds no dot**: `open.orders` becomes `open_orders`, in its header and its chunks, and each rename is
  listed.
- **A name in the catalog holds no dot** (the dot means "a member of"): a dotted file, field, reverse or group name is written with
  `_` (`ORDERS.PLACED` becomes `ORDERS_PLACED`), listed in the dry run with the places outside the catalog that name the old name
  (programs, project files, jobs, saved views; "named by"). What the catalog itself says of it - a ref's target, key and reverse name,
  a computed expression, a column list - is rewritten, and said. Two names that would meet refuse the move.
- **A program named with a dot is not renamed** (`order.total`): its source and its callers need `wmv basic convert`. The dry run
  and the move's report list each one; until it is converted the program, its trust and its jobs keep working under the old name
  (a new deploy of a dotted name is still refused). After converting, deploy it and trust the new source.
- What an SD import left in a file's catalog row - the number of records written, the case-insensitive and no-resize flags, a trigger
  name - is not kept in a file's record. The SD file's next sequential id becomes the file's counter; the rest is kept whole in
  `QUARANTINE` and listed.
- **Nothing is dropped.** A value the move cannot place - a row whose key is not of the kind of the keyspace it would go to, a
  keyspace no catalogued file is in, a definition of no file - is kept whole in the `QUARANTINE` keyspace (a JSON record of what it was
  and why), and counted.

- **Dates, times and datetimes are rewritten as digits** (below): `2026-04-01` becomes `20260401`, `07:05:00` becomes `07050000`,
  `2026-04-01T05:05:00Z` becomes `2026040105050000`. The indexes on those fields are made again, and so are the stored computed
  fields of a file whose dates changed.

- **The keys are made again** (below): the database gets an id of its own and each file one, every encrypted value is opened and
  sealed again so that it is bound to the file, the field and the record, and the keys the app ETags and the bulk plans used are
  derived rather than stored.

- **Settings and state go where they belong** (below, "Settings and state"): format 1 kept the settings, the sign-in lock-out, the
  second-factor steps and each database's own counters in ONE keyspace (4), under dotted keys, as untyped texts. Each now has its
  record: the settings of the system and of each database against the registry ([api.md](api.md#settings)), the lock-out and
  second-factor state, the catalog's and the journal's own state.

## Settings and state

What format 1 kept in its one settings keyspace (4), and where each goes. A **known setting** is checked against the registry
(its name, its type, its range) as it moves; the move is **refused**, changing nothing, when a known setting's value does not read or
lies out of range - the delivered value in its place could loosen what an administrator tightened, and the move never guesses (the design
note said such a value "falls back to the default"; the storage step's rule that the move never guesses, and the rule that high security is
delivered, are followed instead). The dry run names each one; fix it with the build you have (`wmv settings` of the previous
build, or the setting's own page) and move again.

| Format 1 key | What it was | Format 2 |
|---|---|---|
| `setting.elevate.window_secs`, `setting.session.idle_secs`, `setting.session.absolute_secs` (read as `elevate_window_seconds`, `session_idle_seconds`, `session_absolute_seconds`), `setting.http.max_body`, `setting.deployments.keep`, `setting.bulk.undo_days`, `setting.bulk.max_records`, `setting.table.count_cap`, `setting.table.min_count` | system settings, in digits | `SYS_SETTINGS`, one record of the values that differ from the delivered ones (`elevate_window_seconds` ...) |
| `limits` of the AI helper's keyspace (20) | the helper's limits (JSON) | the same record (`ai_tokens_per_day` ... `ai_egress_base`) |
| `setting.db.NAME.users_read_raw`, `developers_promote`, `apps_enabled`, `apps_paused`, `ai_enabled`, `api_enabled`, `report.printers`, and `db.NAME` of keyspace 20 (the helper's record of NAME) | the switches of database NAME, kept in the SYSTEM database | `SETTINGS_HOLDING` of the system database, then `DB_SETTINGS` of database NAME (`users_read_raw` ..., `report_printers`, `helper_enabled`, `helper_provider`, `helper_allow_outside`) |
| `catalog.timezone` | a database's time zone | `DB_SETTINGS` of that database (`time_zone`); a time zone of `UTC` is no override |
| `catalog.version`, `catalog.index_format` | the catalog's count of changes and its text index format | `CATALOG_STATE`, one record |
| `archive.seq` | the archive position the data file has applied | `JOURNAL_STATE`, 8 bytes |
| `setting.signin.fail.USER` and the `locked_until` of the user record | failed sign-ins in a row, and when a lock-out ends | `SIGNIN_STATE`, one record per person: `{"failures", "locked_until"}`; the user record no longer holds `locked_until` |
| `setting.elev.fail.USER` (`count,until`) | failed elevations and the lock | `ELEVATE_STATE`, the same |
| `setting.totp.signin.USER`, `setting.totp.elev.USER` | the last second-factor step accepted | `TOTP_STEPS`, key `signin/USER` or `elev/USER` |
| any other key | nothing in this build reads it | `QUARANTINE`, whole, and counted |

A state value that does not read (a failure count that is not a number) is kept whole in `QUARANTINE` and the person starts with none, which is
what format 1 did with it too. The dry run's lines say what the move does (the fixture's system database, then its `main`):

```
settings and state:
  system settings that differ from the delivered ones: elevate_window_seconds = 600
  security state kept off the user records: 1 sign-in lock-out record(s), 0 elevation lock record(s), 2 second-factor step(s)
  switches of 1 database(s) held in SETTINGS_HOLDING until each has moved to storage format 2 and taken its own: main (3 row(s))
```

```
settings and state:
  taken from the system database's holding record: 3 old row(s)
  database settings that differ from the delivered ones: ai_enabled = true, apps_enabled = true, time_zone = +02:00, users_read_raw = true
  catalog state: 23 change(s) made, text index format 2
```

**A database's switches are held, not moved with the system database.** The switches of every database were kept in the system database, so
the move of the system database cannot put them in a database that has not moved. It keeps the old rows, whole and by database, in
`SETTINGS_HOLDING` (a record per database, readable in the dry run). Each database, **when it moves**, reads its own record (from the
system database's holding record when that has moved, from the system database's old rows when it has not) and takes the switches into its
own settings record: the move record of the database keeps the rows it took, so `wmv db undo-migrate` makes the same settings record again.
The holding record of a database is **released** (removed, with an audit entry) when the database reports storage format 2: at the next
time the system database is opened, or when the database is opened by it. A database that was **absent** when the system database moved
(its files elsewhere) keeps its record until it has been opened once and has moved; `wmv settings show` names the databases whose old
switches are still held. A crash between the two moves is safe: the step `hold-pull` (a database's move, after it has read the holding record
and before it builds anything) is where the debug crash knob stops, and the next open moves the database and takes the switches again.

## Keys and encrypted values

A **database id** (128 random bits, 32 hex digits, written once) and a **file id** (the same, in the file's `file/1` record) are what every
key derives from: the key of an encrypted field is made from the installation's master key, the database's id, the file's id and the
field's id (`fid`) - never from a name, a keyspace number or a position, which can change or be given again. Two other keys are derived the
same way from the database's id and a fixed label (`apps-etag`, `bulk-plan`); none is stored. The move gives a moved database the ids
**derived from its own key file**, so moving a copy of the same database again - restoring from `NAME.format1/` and the new archive - makes
the same ids and the same sealed bytes, and what was written after the move opens in the restored copy.

**Why the move's ids and seals are derived, not random.** Only the move (and a restore that repeats it) makes the ids and the sealed
bytes from the database's own random key and the value itself (the nonce is a keyed hash of the value and what it is bound to), so
moving the same files twice gives the same result and a restore from `NAME.format1/` plus the new archive opens everything written
after the move. No nonce is used for two different values; what it reveals is only that two stored values in the very same slot (file,
field, record) are equal, which the slot already tells. It does not weaken anything written later: every ordinary write is sealed with a
fresh random nonce, and a new database or file gets a random id.

An encrypted value is stored `e2:` (it was `e1:`), bound to the file's id, the field's id and the record's id: a value copied to
another record, field or file does not open. The move, for **every record of every file with an encrypted field**, in this order:

1. **writes the record id in NFC** (a record whose id was stored in NFD is found under its NFC id from now on; the refs by id that
   name it, its index entries and its history follow). A sealed value is bound to the record id, so this comes BEFORE the values are
   sealed again: a value sealed under the NFD id is opened with the NFD id and sealed under the NFC one. Two ids that are one text in
   NFC refuse the move (rename one first, `wmv catalog rename-id`);
2. **opens every encrypted value** with the key format 1 derived (the database's name, the file's old keyspace number, the field's
   position; a database renamed since is tried under the name its key file records too). **A value that does not open refuses the
   whole move**: it is never put in `QUARANTINE`, never dropped, and the dry run names the field and the first records;
3. **seals a value found in the clear** in an encrypted field (a field made encrypted after its data was written, by a build that left
   the data as it was): a field that is encrypted holds no plaintext. The dry run counts them;
4. **seals every value again** in format 2 and opens it again in memory before it is written;
5. makes **every blind index again** (an index on an encrypted field hashes with a key derived from the field's key, which is new).

The verification opens every encrypted value of **both** files - the new one, and the one it makes again from the old file - and compares
what they hold; a value that is not an `e2:` value of its record fails it. Changing a file's catalog so that a field is encrypted
(`wmv catalog field ... --encrypted`, `encrypt_fields`) seals the values already stored there in the same audited transaction; the audit
trail never holds the plaintext it sealed.

**What the move expires.** Format 1 sealed these under a key the new layout does not have, and made them against the stored bytes of
format 1: the **undo records of bulk updates** and the **rows of pending bulk plans**. Each is listed by the dry run and kept whole in
`QUARANTINE`; an undo of one is refused as expired, and a plan is run again from a new plan. The sealed **app ETag key** is not carried
(it is derived now: the ETags a client holds change once).

**The audit trail's old entries stay as they were** (its hash chain is over their bytes): they name a file by the keyspace number it had in
format 1 and hold `e1:` values. The database keeps a write-once **move record** (keyspace 30) with the maps that read them - each file's
id, its old name and number, each field's position, id and key id, the names the format-1 keys may have been made under, and the number of
the last old entry - and a read-only opener of `e1:` values (for tools: the audit listing never shows an old sealed value in clear, it
masks it as it masks every encrypted field). Each entry's body carries its own version, 1 before the move, which says which numbering its
file number is in. A record's history from before the move is listed under the file as it is
called now (`GET /dbs/main/audit?file=CUSTOMERS&id=C1` lists the entries made before the move, and shows an encrypted field masked as it
shows every encrypted field). An entry's body has a version number (2 from the move on).

## Dates, times and datetimes

A `date` is stored as `YYYYMMDD`, a `time` as `HHMMSSCC` (CC hundredths of a second) and a `datetime` as `YYYYMMDDHHMMSSCC` in UTC
([catalog.md](catalog.md)). Format 1 stored ISO 8601 text. The move reads **every value of every date, time and datetime field**
(a list or a group's column value by value, an encrypted one inside its encryption) and:

- **converts a value that is valid ISO**, mechanically: `2026-04-09T22:30:15.250Z` is `2026040922301525` (a trailing zero of the fraction
  is not a digit; `07:05:00.5` is `07050050`);
- **leaves a value that is not valid exactly as it is**, counts it (the dry run names the first records), and counts again the ones
  that read as a valid value of the new form: eight digits stored as text in a date field were not a date in format 1 and are one now
  (`20260401` was invalid; it stays, and now reads as 1 April 2026);
- **never rounds**: a time with more than two fraction digits refuses the move (below);
- **opens, rewrites and seals again** an encrypted date, time or datetime (see "Keys and encrypted values" below: every encrypted value
  is opened with the key format 1 made, a database renamed since is tried under the name its key file records too, and a value that
  does not open refuses the move). The verification compares such a record by what it holds;
- **makes the indexes again** from the rewritten records, an entry for every record that holds a value (an index still building
  gets all of its entries; a value that is not valid is in the index's invalid section, as always), for the indexes on those fields
  and on the stored computed fields of the file; `wmv catalog verify-indexes` is clean afterwards;
- **computes the stored computed fields again** in a file that has them over dates, so a stored text that was built from a date holds
  what the expression gives from the digits. The dry run says how many records changed and how many could not be computed (they
  keep their old value, converted if it was a date). The move needs the BASIC evaluator for this: `wmv db migrate` has it;
- **rechecks `unique`**: two records that would hold the same value after the move, because one of them held digits that were not a
  date before, refuse it.

What a person or a program wrote in ISO keeps its meaning. A query, a form's rule, an `allowed` list, a job's argument and an API
call read an ISO literal as the value it names (`WHERE ODATE >= "2026-04-09"` gives the same rows before and after, in the same
form or as `"20260409"`), BASIC comparisons convert the literal (`d = '2026-04-01'`), and `date_add`, `day_number` and `format`
take either form. The dry run **lists the ISO literals it finds** in deployed programs, forms, apps, saved queries, jobs and
saved views, so they can be read once; a program that builds or splits a date as text (`d[1,4]` for the year) needs the digits:

```
ISO date and time literals in deployed source, forms, saved queries, jobs and saved views (2 place(s)): a query and the API read an ISO literal as the value it names, and BASIC comparisons convert it, so they keep their meaning; read each (a program that builds or splits a date as text needs the digits)
  deployed project file query/april (version 3): 2026-04-01, 2026-05-01T00:00:00Z
  deployed program lateorders (version 3): 2026-04-01
```

After the move the JSON API shows the same ISO as before and `?view=raw` shows the digits (the fixture's order O1, whose date,
time and datetime were `2026-04-01`, `07:05:00` and `2026-04-01T05:05:00Z`):

```
{"id":"O1","fields":[[["C1"]],[["2026-04-01"]],[["07:05:00"]],[["2026-04-01T05:05:00Z"]],[["100.00"]],[["OPEN"]],[["pen"],["ink"]],[["2"],["1"]],[["red"],["urgent"]]]}
{"id":"O1","fields":[[["C1"]],[["20260401"]],[["07050000"]],[["2026040105050000"]],[["100.00"]],[["OPEN"]],[["pen"],["ink"]],[["2"],["1"]],[["red"],["urgent"]]]}
```

| Keyspace | Holds | Keyspace | Holds |
|---|---|---|---|
| 1 `FILES` | a `file/1` record per file | 17 `LIST_CHUNKS` | a chunk of a saved list's ids |
| 2 `SEQUENCES` | a counter | 18 `BULK_UNDO` | the sealed rows one bulk change replaced |
| 3 `USERS` | a user (system database) | 19 `BULK_UNDO_META` | what a bulk change did, when its undo expires |
| 4 `SYS_SETTINGS` | the system's settings record (system database) | 20 `BULK_PLAN_ROWS` | the sealed rows of a pending bulk plan |
| 5 `TOKENS` | an API token (system database) | 21 `BULK_PLAN_ROWS_EXPIRY` | when they expire |
| 6 `ACTION_CONFIRMATIONS` | an agent approval (system database) | 22 `BULK_PLANS_USED` | a bulk plan that was run |
| 7 `PROGRAMS` | one program of one deployed version | 23 `APP_AUDIENCES` | an app's audience |
| 8 `PROJECT_FILES` | a form, app or query of a version | 24 `APP_VIEWS` | a saved table view |
| 9 `DEPLOYMENT` | which version is live | 25 `DB_ID` | the database's id (written once) |
| 10 `DEPLOY_VERSIONS` | what is known of a version | 26 `AI_PROVIDERS` | an AI provider (system database) |
| 11 `DEPLOY_FROZEN` | a version's frozen forms | 27 `AI_STANDING` | a standing text of the AI helper |
| 12 `TRUST` | a program's trust | 28 `AI_USAGE` | the tokens a person used today |
| 13 `JOBS` | a job | 29 `QUARANTINE` | a value the move could not carry |
| 14 `JOB_POLICIES` | a job's failure rules | 30 `MOVE_RECORD` | what the move from format 1 recorded (written once) |
| 15 `JOB_RUNS` | a run of a job | 31 `DB_SETTINGS` | a database's settings record, in that database |
| 16 `LIST_HEADERS` | a saved list's header | 32 `CATALOG_STATE` | the catalog's count of changes and text index format |
| | | 33 `JOURNAL_STATE` | the archive position the data file has applied |
| | | 34 `SIGNIN_STATE` | a person's failed sign-ins and lock-out (system database) |
| | | 35 `ELEVATE_STATE` | a person's failed elevations and lock (system database) |
| | | 36 `TOTP_STEPS` | the last second-factor step accepted (system database) |
| | | 37 `SETTINGS_HOLDING` | the old switches of a database that has not moved (system database) |
| | | 38, 39 | not assigned |
| | | 40 and up | a file's records, then its indexes |

The AI helper's limits and its per-database switches are settings (`ai_tokens_per_day` ..., `helper_enabled` ...), in the settings records.
(The storage step's plan numbered the fixed keyspaces 1 to 31; the settings and state stage needed eight more kinds of record than the 31
had room for, so files now start at 40.)

The move is made in four steps:

1. **Checks.** The old files are read without being written: row counts per keyspace, the *refusing conditions* below, and the free
   disk space (the old files, the new ones and a margin). If anything refuses, nothing is changed and the reasons are printed.
2. **Builds.** `NAME.wmv.new` is written in small batches (never one huge transaction), then checked against the old data file by a
   separate reading pass that makes the layout again from the old file itself (nothing the build did is trusted): every row the
   layout gives is looked up in the new file and must hold exactly that value, each keyspace of the new file must hold exactly as
   many rows as the layout gives (none extra, none written over another), and each `file/1` record must read back, through the
   catalog's own reader, as the file it was made from. A new archive `NAME.wal-archive.new` and
   a copy of the audit journal `NAME.audit.new` (with two entries added: one that records the move - counts and the head of the
   old archive - and one that anchors the new archive's first frame number and hash) are made and fsynced. Last, a small marker
   file `NAME.move-ready` is written holding a digest of each of the three new files: only new files that match a whole marker
   are ever used by a later attempt.
3. **Keeps the old files.** The four old files - data, key, audit journal and archive - are copied, after their write-ahead logs
   are folded in, into the directory **`NAME.format1/`** beside the database, **under their original names**.
4. **Switches.** `NAME.wmv.new` is renamed over `NAME.wmv` (this one rename is the point of no return), then the new archive and
   the new audit journal take their places.

The new archive **continues the old one's frame numbers and hash chain**, so the audit journal's anchors and the position the data
file records stay valid. It continues from the last batch the database applied: frames after it - a batch the store refused and
the abort frame that says so, or a half-written last frame - changed nothing and are not carried over (they stay in the old
archive in `NAME.format1/`). Its frames now have a 64-bit length (format 1 had a 32-bit one, which cut a frame of 4 GiB or more),
and opening an archive reads it frame by frame instead of loading it whole. A last frame that does not check out and ends the
file, or a file that ends in zero bytes, is treated as a crash's torn tail: it is cut off and kept in `NAME.wal-archive.torn`
(`.torn.1`, `.torn.2`, ... - an earlier one is never overwritten).

Every command that opens a database does the move first, and says so on standard error:

```
wmv: system is in storage format 1; moving it to format 2 (16 rows; the old files are kept in /var/lib/wmv/system.format1)
```

A second open of a moved database changes nothing. If the machine stops at any moment of the move, the database is either still the
complete format-1 database or the complete format-2 one; the next command that opens it finishes the move (or starts it again).
A half-built `NAME.wmv.new` is deleted by the next attempt. New files left by a stopped move are used only when `NAME.move-ready`
is there, whole, and matches them, and (after the switch) only to replace a journal that is still the format-1 one: a database
made afresh under the same name never takes them. If a stopped move's new files do not match, the command refuses and names the
file; the four old files in `NAME.format1/` are then copied back over the database's and the database is opened again.

**Who runs the move.** The files must stay owned by the user the service runs as. A command run as another user (root, say)
therefore **refuses** to move a database it does not own, and names `wmv db migrate NAME`; run that as root and it gives every new
file and the backup directory to the old data file's owner and group before they are put in place.

Deleting a database (all four files) leaves `NAME.format1/` and the files of a move that did not finish. Making a database of
the same name is refused while the unfinished move's files are there; removing the database removes them, and **refuses**, naming
`NAME.format1/`, until it is asked to remove that directory too.

## Look first: the dry run

```
wmv db migrate --dry-run NAME [--data-dir DIR] [--key-file FILE]
```

changes **no file** and prints what the move would do: the files and their sizes, the rows and bytes per keyspace **and what each
becomes**, the file records, the **aliases it would drop with every place that names each**, the saved lists it would rename, what it
would keep apart in `QUARANTINE`, **for each date, time and datetime field how many values it would rewrite and how many invalid
ones stay** (and how many of those would read as valid in the new form), the **ISO literals** in deployed source and saved queries,
the archive's frames and head, the free space needed and found, the steps, and the **refusing conditions** it found. The exit status is 1 when the move would be refused. `wmv db migrate NAME` does the move now, without
waiting for the first open; `system` names the system database. `wmv db migrate --list-steps` prints the names of the steps, one
per line.

What it says for the sample database of the format-1 tests (abridged; the paths are shortened):

```
wmv db migrate --dry-run main
```

```
main is in storage format 1; this build uses format 2
keyspaces (format 1, and what each becomes in format 2):
      keyspace        rows         bytes  holds -> becomes
             1           3            56  the catalog (one row per file) -> FILES: 3 file/1 record(s) in all
             4           4            92  settings and state -> merged into other records (3), JOURNAL_STATE 1 row(s)
             5           3          1680  field definitions -> merged into the file/1 records
             6           2           101  saved select lists -> LIST_HEADERS 1 row(s), LIST_CHUNKS 1 row(s)
             7          21          4432  programs, approvals, jobs, audiences, saved views, bulk records -> PROGRAMS 2 row(s), PROJECT_FILES 6 row(s), DEPLOYMENT 1 row(s), ...
            16           3           291  the records of CUSTOMERS -> keyspace 40
            17           4           267  the records of ORDERS -> keyspace 41
            18           1            16  the records of NOTES -> keyspace 42
    2147516418           3           434  an index of CUSTOMERS (field id 2) -> keyspace 2150105090 (an index)
  total: 56 rows, 7786 bytes; 1 value(s) quarantined
files: 3 file/1 record(s) replace the catalog rows and definitions (each file moves up 24 keyspace numbers; its indexes with it)
  CUSTOMERS: keyspace 16 -> 40
aliases dropped (1): format 2 has none; each is kept whole in QUARANTINE, with the places that name it
  CUSTOMERS alias COMPANY of NAME (heading "Company")
    named by: nothing found
saved lists renamed (1): a name holds no dot, so a dot is written _
  dev: open.list -> open_list
dates, times and datetimes (stored from now on as YYYYMMDD, HHMMSSCC and YYYYMMDDHHMMSSCC in UTC; every value that is valid ISO is rewritten, an invalid one stays as it is):
  ORDERS.ODATE (date): 3 value(s) rewritten, 1 not valid and left as they are (e.g. O5)
  ORDERS.OTIME (time): 2 value(s) rewritten, 1 not valid and left as they are (e.g. O5)
  ORDERS.OWHEN (datetime): 3 value(s) rewritten, 1 not valid and left as they are (e.g. O5)
...
the move would be REFUSED:
  - ORDERS.OTIME: 1 record(s) hold a time with more than 2 fraction digits (e.g. O2); the new stored form keeps 2 - round the values deliberately, or make the field text (see docs/upgrading.md)
```

An alias is **named by** a computed field or a column list of its file, or by a deployed program, project file (a form, an app, a
saved query), job or saved view that names both the file and the alias as whole words: a person reads each to see whether it meant
the alias. Fix those before the move or after it; the move changes none of them. Each dropped alias is kept whole - its field,
heading, width, pattern and the places that name it - in a `QUARANTINE` record (`{"kind":"alias",...}`) so the information is not
lost. After the move the same lists are printed once more, with `moved main to storage format 2: ...`.

## Refusing conditions, and what to do about each

A refusal leaves the format-1 database exactly as it was. Fix the cause with the build you have, then open the database again.

- **A multi2 field outside any group** (`FILE.FIELD: a multi2 field outside any group`). A field holding lists of lists is kept
  in format 2 only inside a group. Put the field in a group, or change its shape to a plain list, with `wmv catalog`
  (see [catalog.md](catalog.md)); if the nesting meant something, move that data first.
- **A time or datetime with more than two fraction digits** (`FILE.FIELD: N record(s) hold a time with more than 2 fraction
  digits`). The format-2 stored form of a time keeps hundredths of a second. Round the values yourself - the dry run names the first
  records - or make the field `text` so the value is kept as written. WebMV never rounds for you. (Trailing zeros do not count:
  `07:05:00.250` is two digits.) Encrypted times are inspected too (the move opens them with the master key).
- **An encrypted value that does not open** (`FILE.FIELD: N encrypted value(s) do not open with the keys the move has`) - of any
  encrypted field, not only a date - or that the move holds no key for (`move the database with wmv db migrate DATABASE`, which has
  the master key). The move never guesses, never quarantines and never drops a value: find why (a database renamed, a key file
  replaced) first.
- **Two record ids that are one text in NFC** (`FILE: record ids that are the same text once written in NFC (A and B)`): the move writes
  ids in NFC and never merges two records. Rename one (`wmv catalog rename-id`) first.
- **A `unique` date, time or datetime field that two records would now share** (`FILE.FIELD: unique, and after the move two records
  would hold the same value`): one of them holds digits that were not a date before and now are one. Change one of them first.
- **Stored computed fields over dates, and no evaluator** (`...must be computed again from the rewritten values`): run the move
  with `wmv db migrate`, which has the BASIC evaluator.
- **A definition that cannot be read** (`FILE: its definition cannot be read; ...`). The move does not carry what it cannot read:
  `wmv dump` of the old file shows the definition; repair it with the previous build.
- **A setting whose value does not read** (`the system setting setting.elevate.window_secs (elevate_window_seconds): elevate_window_seconds is "0": ...`,
  `the switch setting.db.main.users_read_raw ... format 1 stored a switch as 1 or 0`, `catalog.timezone ("Mars/X"): ... is not a time zone`, a
  limit of the AI helper that is out of range). The move does not put the delivered value in its place (that could loosen what was tightened) and
  does not guess: set the setting to a valid value with the build you have, or remove the key, then move again. A key that is no setting at all is not
  a refusal: it is kept in `QUARANTINE` and listed.
- **Two saved lists that would have the same name** (`the saved lists a.b and a_b of ann would both be named a_b`).
  A dot in a list's name becomes `_`; if that name is already another list of the same person's, one of them is renamed first (delete
  the list and save it again under another name).
- **A file number format 2 cannot give** (`FILE is in keyspace N: format 2 numbers a file up to 32767`), **a file in a keyspace that
  is not a file's in format 1**, or **two files in one keyspace**.
- **An index on a field id above 2047.** Format 1 kept such an index in a keyspace it shared with another field's; drop it
  (`wmv catalog index FILE FIELD --off --db DB`) and make it again after the move.
- **The archive and the data file disagree.** The archive holds frames the data file has not applied (the database stopped between
  archiving a batch and applying it): open the database once with the previous build, which recovers it, then move it. Frames
  missing from the end of the archive: restore the archive from a backup.
- **Not enough free space.** The message gives the bytes needed (new files, the backup copy and a margin) and the bytes free in the
  data directory. Free the space, or move the data directory to a larger disk. When the system does not say how much is free,
  the dry run and the move say that the check was not made.
- **A database file that is a symbolic link.** The move does not follow links; put the file itself in the data directory.
- **`NAME.format1` exists and is not a copy of the current files.** An earlier backup is never overwritten or deleted: rename or
  remove it yourself when you no longer need it.

## Going back

The directory `NAME.format1/` (for a database moved from format 2: `NAME.format2/`) holds the four files of the database as the previous build left them, **under their original names**,
so the previous build opens them there: point it at that directory (`--data-dir`) or copy the four files back over the database's.
Anything written after the move is not in them. Nothing in the old files marks them as moved; a build that is too old to know
format 2 **refuses a format-2 file** (it sees a format number it does not know, and an archive whose first bytes are `TFMDWAL2`, a historical identifier kept so that existing data stays readable)
rather than read it as empty.

The backup is yours to delete once you are sure: WebMV never removes it. It holds a full copy of the database, so it takes the same
space again.

## Restoring after the move

The backup's data file is the database exactly as it stood where the new archive begins, so it is a base for **replay**: replaying
the new archive over a copy of `NAME.format1/NAME.wmv` brings it to any later point. The replay first moves the copy to the
current layout itself - by the same transform the move made, built beside the copy and checked against it before it replaces it
(`db::migrate::replay`, or `replay_keyed` with the master key's root for a database that has encrypted values: it gives the same ids
and the same sealed bytes as the move did; the journal's own `archive::replay` refuses a base that is still in format 1) - copy the file first,
replay writes it - and then applies the archive's frames, so the result equals the live database. Frames from before the move are in
the old archive, kept in `NAME.format1/`, which only the previous build reads.

```
wmv db undo-migrate NAME --from DATA/NAME.format1 [--out FILE] [--data-dir DIR] [--key-file FILE]
```

does this and checks it: it rebuilds the data file from the old files in `--from` (the data file, key file and audit journal of the move,
and the live archive), into `FILE` (default `NAME.restored.wmv` in the data directory; an existing file is never overwritten), and compares it
with the live data file row by row. It uses the same names for the old keys that the move used (the database's name and the one its key
file records, so a renamed database restores too), reads the number of old audit entries from the old journal, and refuses, as the move
does, a value that does not open. Nothing live is written. Exit status 1 and a list when the two differ (a live database that was written after
the archive was read will differ: stop it first).

Other conditions the move refuses are listed by the dry run: a record id that breaks the id rules (a mark or control character, a leading or
trailing space - `FILE: N record id(s) break the id rules`), two ids that are one text once written in NFC even when one is ASCII (the Kelvin
sign and `K`), and an encrypted value that does not open. Values that look sealed (`e1:`, `e2:`) at a position that is not encrypted are listed
too and carried exactly as they are. A position of a dropped field is never given to a new field, whether the position is asked for or named.

## To a new machine, or a newer WebMV

A move to storage format 3 happens on the machine that holds the databases. Moving the **whole installation** to another machine is a
different step, and it needs the **recovery key** ([backups.md](backups.md#the-recovery-key-and-the-recovery-kit)): install the same WebMV
or a newer one there, carry the backups folder, and `wmv install --restore DIR --recovery-key-stdin` brings every database back from its
newest verified backup (a backup in an older storage format than this build restores is refused: bring the machine to the build that made it
first, then move). Make the recovery key and prove it kept *before* an upgrade you cannot undo: an upgrade that goes wrong on a machine
that is then lost is the case it is for.

## For testers

A debug build (never a release build) reads the variable `WMV_TEST_CRASH_AT=<step name>` and aborts at the start of that step,
to test that a crash leaves a whole database; the names are those of `wmv db migrate --list-steps`. A release build contains no
code that reads it. `hold-pull` is reached only by the move of a database other than `system`: with the system database moved already, the
crash leaves the system database in format 2 holding that database's old switches and the database whole in format 1; the next open moves it.
