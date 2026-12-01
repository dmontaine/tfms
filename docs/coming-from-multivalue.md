Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# Coming to tfmd from multivalue

This page is for a developer who knows a traditional multivalue system - Pick, UniVerse, UniData, D3, jBASE, OpenQM / ScarletDME or SD -
and is moving an application to tfmd. It is general multivalue, not one product: where the products differ it says "in most
systems", or names them. It has three parts:

1. [What is unfamiliar](#1-what-is-unfamiliar): each multivalue idea beside its tfmd form, and where to read more.
2. [What was unsafe, and tfmd's answer](#2-what-was-unsafe-and-tfmds-answer): the risk, what tfmd does, and what an administrator can
   still loosen.
3. [How to convert](#3-how-to-convert): the steps in order, what each one changes, and what it never does.

The tutorial book tells the same story as one worked example, with every command run: [chapter 18](book/18-coming-from-multivalue.md).
[Appendix B](book/appendix-b-new-to-mv.md) lists the technologies that tfmd uses and an older multivalue system did not have (HTTP, JSON,
tokens, TLS, Unicode, and so on).

**What stays the same.** The data model is the one you know: a **file** of **records**, each with an **id**; a record is a list of
**fields**, a field a list of **values**, a value a list of **subvalues**. Dynamic arrays and the three marks are still there (`fm`, `vm`,
`sm`, and `tm` for the text mark), `<f, v, s>` still reads and writes them, and BASIC still looks like BASIC. You can still write a
record before you describe it. The query language still reads like English.

**What is different in one line.** tfmd is built to be closed when you receive it, and a change from old behaviour is never silent:
where an older system would have done something surprising, tfmd stops with a message that says what to write instead. You open things
up on purpose, and part 2 lists each one.

Examples on this page were run on the built `tfmd` against the sample of chapter 18: files `CUSTOMER` and `ORDERS`, made from SD files.

---

## 1. What is unfamiliar

### Describing data

| Multivalue idea | In tfmd | Read more |
|---|---|---|
| **The VOC** (verbs, files, pointers, sentences, paragraphs, phrases, menus, settings in one file of mixed records) | There is no VOC. Each job has its own home, one kind of thing each: verbs and keywords are part of the language and the query grammar; files are the **catalog**; catalogued programs are the **deployment** (the project's `.bas` files); sentences and paragraphs are saved queries and jobs; phrases are named column lists; menus are apps. | [catalog.md](catalog.md), [api.md](api.md) (projects), [scheduler.md](scheduler.md), [studio.md](studio.md) |
| **A dictionary for each file**, with item types `D`, `I`, `C`, `A`, `S`, `X`, `PH`, `L` | **One catalog for the database**, with four kinds of item: a **stored field** (name, type, rules, one position), a **reference** (a field that holds the id of a record in another file, with a name each way), a **group** (fields that belong together) and a **computed field** (a formula). The types `A`, `S` and `C` are gone. Headings and format widths belong to the field or to a report. | [catalog.md](catalog.md) |
| One name for a position, and several **aliases** for it | A field has **one name**. A second view of the same data is a computed field. | [catalog.md](catalog.md) (no aliases) |
| **Names with dots** (`ORDER.DATE`) | Names are letters, digits and `_` (`ORDER_DATE`). The dot means only "a member of" (`session.user`, `status.paid`). The import renames, and lists each rename. | [catalog.md](catalog.md), [basic.md](basic.md) |
| **Conversion codes** (`MD2`, `D4/`, `MCU`, `MT`) held in the dictionary | A **type** (`number(2)`, `date`, `time`, `integer`, `text`, `boolean`) that decides the stored form, how values compare and sort, and how they are shown. | [catalog.md](catalog.md) |
| **Scaled integers** for money (`449.99` stored as `44999`) | An exact decimal with a fixed number of places: `number(2)` holds `449.99`. A value with more places than the field is an error, never rounded. | [catalog.md](catalog.md), [basic.md](basic.md) |
| **Internal dates** (a day number, day 0 is 31 December 1967 in most systems) and **internal times** (seconds) | A date is stored as digits `YYYYMMDD`, a time as `HHMMSSCC`, a datetime as `YYYYMMDDHHMMSSCC` **in UTC**. They are shown as ISO 8601 (`2026-11-23`) and a program may ask for the stored digits (`?view=raw`). Adding a number to a date is refused; use `add_days`. `$LEGACY_FORMS` is refused too (B0263): `tfmd basic convert` drops it and lists the day-number arithmetic to check. | [catalog.md](catalog.md), [basic.md](basic.md) |
| **I-types and correlatives**: `TRANS(file, key, field, code)`, `@RECORD<n>`, arithmetic on whole multivalued fields | A **reference** replaces `TRANS`: a query writes `CUSTOMER.NAME`, in either direction, with no join. A **computed field** is a formula that names the fields it reads (`upcase(name)`, `left(name, 10)`). A formula that reads the whole record (`@RECORD<n>`) is refused in a file that has an encrypted field. | [catalog.md](catalog.md), [queries.md](queries.md) |
| **Associations** (multivalued fields that line up) | A **group**: fields that belong together, kept parallel. Values of groups of unequal length are padded with empty values, never refused. | [catalog.md](catalog.md) |
| **Q-pointers**, remote files, the `L` item and a file in another account | None. A reference stays inside one database. Each database has its own key and its own people and grants. | [security.md](security.md) |
| **Accounts** | **Databases**, and three roles of person: admin, developer and user, with grants per file. | [security.md](security.md) (section 4) |
| **Case folding**: names in any case, a file name `orders` or `ORDERS` | A BASIC name has one spelling in lower case (two spellings of one name are an error). Catalog names, record ids and collection keys are exact. An id is kept in **NFC** form, and an accented letter written two ways is one id. Text sorts by the Unicode collation (`a` before `A`). A case-blind field is declared `--ci`. SD's right-justified dictionary sort ordered numbers by value within a column; in tfmd a number field sorts by value, and a **text** field that holds numbers (`file2`, `Room 10`, `v1.9`) gets the same with natural order: `BY field NATURAL`, or `--natural` on the field (`2` before `10`). | [basic.md](basic.md), [importing-from-sd.md](importing-from-sd.md) |
| **Bytes** and single-byte text, `NLS` | Text is UTF-8. `len` counts characters. An import reads UTF-8 by default and `--from latin1` converts single-byte text. | [importing-from-sd.md](importing-from-sd.md) |

### Programming

| Multivalue idea | In tfmd | Read more |
|---|---|---|
| **`ICONV` / `OCONV`** with code strings, and a mask after a value (`x 'R#10'`) | `parse(text, 'date')` is the way in (what a person typed into the stored form) and `format(value, 'date.short')` the way out. A mask is `format(x, width = 10, align = 'right')`. Code strings and `fmt` are refused with the replacement named. | [basic.md](basic.md), book chapter 6 |
| **`@` variables** (`@DATE`, `@LOGNAME`, `@FM`, `@TRUE`) | Named values: `today()`, `now()`, `session.user`, `session.database`, and constants `fm`, `vm`, `sm`, `tm`, `true`, `false`. The writable ones are gone. | [basic.md](basic.md) |
| **`DIM`, `MATREAD`, `MATWRITE`, `MAT`** | Lists, collections and record values. The converter lists each one, because the shape of the data decides which. | [basic.md](basic.md) |
| **`COMMON`** | Module-level variables of a module (`use name`) and session values. | [basic.md](basic.md) |
| **`GOSUB`, `GOTO`, `ON ... GOSUB`, labels** | A `subroutine` that you `call`, and `begin case`. `GOTO` is gone: use `loop`, `exit`, `continue` or a routine. A block that is only entered by `GOSUB` and left by `RETURN` is converted for you. | [basic.md](basic.md) |
| **File variables**: `OPEN 'ORDERS' TO F` and `READ R FROM F, ID` | There is nothing to open: the file is named where it is used, by the catalog's name (`x = read(orders, id)`, `has(orders, id)`, `write x to orders, id`). `open`, `read x from f, id` and `exists(...)` are compile errors (B0258, B0259) and `tfmd basic convert` rewrites them. | [basic.md](basic.md) |
| **`EXECUTE` / `PERFORM`** of a sentence | `EXECUTE` of text built from data is refused in code that the API can reach (B0141; the form is `execute query 'literal' using params`). In the build used for this page, `EXECUTE` stopped with `sys.feature.not_yet_available`. | [basic.md](basic.md), book 18.8 |
| **Select lists** (`SELECT F`, `READNEXT`, numbered lists) | `select f` and `readnext` run. In a query, `SELECT file WHERE ... TO name` makes a named list, kept by the server for 24 hours; permanent saved lists are not built. | [queries.md](queries.md) |
| **`LOCATE`** | `find(list, value)` (0 when absent) and `insert_sorted`. | [basic.md](basic.md) |
| **Substrings** `s[1,3]`, `s[n]`, `FIELD()`, the five-argument `REPLACE` | `left`, `mid`, `right`, `field`, `replace_at`. | [basic.md](basic.md) |
| **`PRECISION n`** (rounding after each step) | Arithmetic is exact decimal and is rounded only when it is shown (6 places). Write `round(x, 2)` where the rounding was wanted. The converter lists every `PRECISION`. | [basic.md](basic.md) |
| **`AND` / `OR`** grouped from left to right, `**` chains, a `//` as integer division | Mixed `and` / `or` without parentheses is an error (B0120) and so is a `**` chain. `and` and `or` stop at the first answer. `//` starts a comment; whole-number division is `idiv`. | [basic.md](basic.md) |
| **Strings in backslashes** `\O'Brien\`, comments with `!` or `;*`, `CRT`, `DISPLAY` | `'O''Brien'` or `"O'Brien"`; `*` or `rem` at the start of a line and `//` after code; one `print`. | [basic.md](basic.md) |
| **`@(x,y)` screens**, `INPUT @`, `PRINT @(-1)`, printer pass-through | Not built. The terminal interface is a later step (book chapter 13). A statement that only makes sense on a printer or a terminal raises `sys.feature.not_yet_available` when it is reached, so nothing looks as if it worked. | [basic.md](basic.md) |
| **Locks** `READU`, `LOCK`, `LOCKED` | `READU`, `READL`, `WRITEU`, `RELEASE`, `LOCKED` and `begin transaction` / `commit` are compile errors (B0260). Reads and writes that belong together go in `transaction` ... `end transaction`; its end commits and a change by someone else is `record.conflict`. Over the API a write says what it expects (an ETag). | [basic.md](basic.md), [api.md](api.md) |
| **Errors by `STATUS()`**, `ON ERROR` | Named errors (`record.invalid`, `sys.data.scale`), which `try` ... `catch` can catch. A run that stops prints the code, the message and the line. | [basic.md](basic.md) |

### Asking and running

| Multivalue idea | In tfmd | Read more |
|---|---|---|
| **TCL verbs**: `LIST`, `COUNT`, `SUM`, `SELECT` | The same words, in the query language: `LIST ORDERS CUSTOMER.NAME AMOUNT WHERE STATUS = "OPEN" BY AMOUNT`. Names have no dots, dates are quoted ISO text (`"2026-04-05"`), and a value from outside goes in as a parameter (`:name`), never joined into the text. | [queries.md](queries.md), book chapter 5 |
| **A field on its own** as a condition (`WHERE PAID`), `<>` over several values, `EVERY` over none | Their meaning was made exact, and each says so when it runs. `tfmd query convert` keeps the old answer. | [queries.md](queries.md) |
| **The other TCL verbs**: `CREATE.FILE`, `COPY`, `ED`, `LISTU`, `LOGTO` | Subcommands of one program: `tfmd catalog`, `tfmd user`, `tfmd db`, `tfmd project deploy`, `tfmd job`, and the same through the HTTP API and the studio. | [getting-started.md](getting-started.md), [api.md](api.md) |
| **The terminal session** that is the only way in | A **server** with an HTTP / JSON API. The studio in a browser is one client of it, a program with a token is another. | [api.md](api.md), [studio.md](studio.md), book chapter 20 |
| **Catalogued programs** and `CATALOG` | `tfmd project deploy` checks a whole project and stores a **candidate**; `tfmd deployment promote` makes a version live; rolling back is promoting an older one. | [basic.md](basic.md), [api.md](api.md), book chapter 15 |
| **Phantom** processes and `at` / `cron` | **Jobs**: a deployed program that runs on a schedule inside the server, as the person who defined it. | [scheduler.md](scheduler.md), book chapter 17 |

---

## 2. What was unsafe, and tfmd's answer

tfmd is delivered **closed**. Where a capability could go either way, it is off, and an administrator opens it on purpose, for one
person or one database, with a command that is written to the audit trail. Each item below says what the risk was, what tfmd does, and
what can still be loosened. Where nothing can, it says so: some protections have no switch.

### Data and passwords in plain text on disk

- **The risk.** In most systems a data file can be read with any editor, and passwords and keys sit in plain files.
- **tfmd.** Every database file is encrypted as a whole (AES-256, a check on every page), with the ids, indexes and catalog inside the
  encryption, and so are the audit and archive files. Passwords are hashed with Argon2id. An API token is shown once and only a keyed hash
  is kept. The system never writes a password or token into the audit trail.
- **Loosen.** Nothing: there is no unencrypted mode. The master key is a file beside the data on a development machine, which tfmd
  says out loud when it makes it; `tfmd install` is designed to seal the key with `systemd-creds` instead (the installer has not yet
  been tested on a real machine). Back up the data folder and the key separately.

### A field everyone can read

- **The risk.** A tax number or a medical field is readable by anyone who can read the file.
- **tfmd.** A field marked **encrypted** is sealed again with its own key. Only people granted `decrypt` on it see it; everyone else,
  administrators included, sees `***`. A formula that reads the whole record (`@RECORD`) is refused in a file that has an encrypted
  field.
- **Loosen.** Grant the right to a person for a field: `tfmd user role NAME developer --db DB && tfmd user grant NAME --db DB --decrypt FILE=FIELD`. An administrator can open
  a field for a short time ("break glass", only in admin mode, always audited).

### Telnet and plain-text connections

- **The risk.** A session crossed the network without protection.
- **tfmd.** The server listens on `127.0.0.1` and a Unix socket, and nothing else. The way in from outside is TLS at **Caddy**, a web
  server that the installer puts in front of tfmd. Sessions use a `__Host-` cookie that is `Secure`, `HttpOnly` and `SameSite=Strict`,
  with a token against cross-site requests.
- **Loosen.** tfmd has no switch to listen on another address. You decide what Caddy shows to the network. (A terminal interface over
  `ssh` is planned, not built.)

### No field types: garbage accepted without a word

- **The risk.** `soon` in a date field, `twelve` in an amount, and the report that adds them is wrong without an error.
- **tfmd.** A field has a type, and a value that does not fit it is **invalid**: stored as it was written, found with `WHERE f IS INVALID`,
  counted by `tfmd catalog check`. A field you mark `checked` refuses a bad write with `integrity.violation`, naming the record and
  field. An invalid value is never guessed at: any arithmetic with it gives Invalid, and every comparison is false. A **checked**
  reference also protects the other end: a record that is referred to cannot be deleted. There is no cascade.
- **Loosen.** Checking is **off as delivered for what you import**, and you turn it on field by field once the data is clean. A field
  cannot be checked while it has a violation. `tfmd catalog checked FILE FIELD --off --db DB` turns it off again.

```
tfmd catalog check ORDERS --data-dir work/data --key-file work/data/system.master --db shop
```

```
catalog check ORDERS: 5 record(s), 2 violation(s)
  CUSTOMER: 1 missing_ref
  ORDER_DATE: 1 invalid
  e.g. ORDERS O5: CUSTOMER refers to 'C9999', which is not in CUSTOMER
  e.g. ORDERS O5: ORDER_DATE holds 'soon', which is not a valid date
```

### Shell escapes: `SH`, `!`, and `EXECUTE` of built text

- **The risk.** A program, or a person who could make a program do it, ran any operating-system command.
- **tfmd.** `$EXECUTE`, `TTYGET` and `TTYSET` and printer pass-through are compile errors that name a replacement. A form handler never
  reaches the operating system. `EXECUTE` of text built from data is an error in any code the API can reach (B0141). A program reaches
  the operating system only through the `os` statements, and its `os` access, like its definer rights (`RUNS AS`), is **trusted by an
  administrator by the digest of its source**: a changed source needs trusting again, and withdrawing a trust takes effect at
  the next call.
- **Loosen.** An administrator trusts a program's `os` access, or its definer rights, by the digest of its source (`tfmd trust`, or
  the API in admin mode). Nothing else opens the operating system to a program.

### Sentences built from strings

- **The risk.** `EXECUTE 'LIST CUSTOMER WHERE NAME = "':NAME:'"'` is wrong for a name with a quote in it, and a person who types the name
  chooses the sentence.
- **tfmd.** A value goes in as a **parameter**, so it is a value and never part of the sentence (in BASIC: `execute 'LIST orders WHERE
  amount > :limit' using limit = lim`). Only **names** may be computed into a sentence - `execute $'LIST {fname} BY {sort_field}'`,
  where each `{...}` is looked up as a file or a field and a wrong one stops the run with `file.unknown`, `field.unknown` or
  `name.invalid`; a `{...}` where a value goes is refused (B0256). A query tree can also be sent as data.

```
tfmd query run 'LIST CUSTOMER NAME WHERE NAME = :n' --param 'n=x" OR NAME <> "' --data-dir work/data --key-file work/data/system.master --db shop
```

```
ID    Name
----  ----
0 record(s) listed
```

- **Loosen.** Nothing. A sentence typed by a person is a sentence, and a sentence with `AND` and `OR` mixed without parentheses is
  refused until the person says which they meant.

### Locks that were unbounded or left behind

- **The risk.** A `READU` lock held while a person thinks stops everyone else, and an error can leave it held.
- **tfmd.** The default is **optimistic**: no lock is held between reading and saving, and a write says what it expects (an ETag). A
  stale write is refused as `record.conflict` and the answer carries the current record. Where a program must lock across requests,
  a lock belongs to the session or token, waits a stated time (`423 lock.timeout`), and is gone when the session ends. A restart of
  the server leaves no locks.
- **Loosen.** Nothing to open: the locks API is there and is bounded.

### No transactions

- **The risk.** A failure half-way left half of an update.
- **tfmd.** `transaction` ... `end transaction` in BASIC, and `POST /dbs/{db}/batch` over the API, apply all of a set of writes or
  none, each with its own precondition. The database commits through a log that is checked when it opens; a database whose commit
  archive does not match is refused, not read as well as possible.
- **Loosen.** Nothing.

### No record of who did what

- **The risk.** After a change, nobody could say who made it, or whether the log had been edited.
- **tfmd.** Every database has an encrypted **audit journal** of every write, delete, sign-in, failed sign-in, token and grant change,
  with who, when, from where and which field numbers, and never a password or a token. Each entry holds the hash of the one before it,
  so `tfmd audit verify` shows an edit or a removal. A file can be marked `sensitive`, and then every **read** of it is an entry as well.
  If the audit write fails, the operation fails.
- **Loosen.** Nothing turns the audit off. (Retention settings and an export are not built yet.)

```
tfmd audit verify --db shop --data-dir work/data --key-file work/data/system.master | cut -d';' -f1
```

```
shop: audit chain of 81 entries verifies
shop: 24 transaction archive frame(s) authenticate, and the anchors between the journals match
```

### A change that every account could see

- **The risk.** One file or program change showed up everywhere, and a person with access to an account had all of it.
- **tfmd.** A person has a role in a database (developer or user) and may be narrowed to some files and rights (`read`, `create`,
  `update`, `delete`, `run`). A **user** reaches the data only through the published applications and programs written for them, and has no raw
  record access. A developer's new version is a **candidate**, and nobody runs it until an administrator promotes it (unless the database's
  setting `developers_promote` allows developers to).
- **Loosen.** `users_read_raw`, a setting of a database, lets every user of it **read** raw records under their grants. It is off. It
  bypasses every application's narrowing, so turn it on only when every user may see what their grants allow. Only an administrator in
  admin mode changes it, and the change is an audit entry.

### Pointers into other accounts

- **The risk.** A Q-pointer made another account's file part of yours, with its rights.
- **tfmd.** There is no such thing. A reference joins two files of one database. A program reaches another database only through the HTTP
  API, with a token that belongs to one person, one database and one role, expires, and is never admin.
- **Loosen.** A token needs two switches, both off as delivered: the person's `api` flag and the database's `api_enabled`
  (`tfmd user api NAME on`, `tfmd db api DB on`).

### Mixed kinds of record in one file

- **The risk.** A file held data records, and settings and pointers, in one place, and the first field of a record decided what the
  rest of it meant.
- **tfmd.** One kind of record in each file, and the same for the system's own storage. The file's description is one record. A
  stored field has exactly one name and one position.
- **Loosen.** Nothing.

### Numbers rounded to `PRECISION`, and money in integers

- **The risk.** A result was rounded after each step, and a scaled integer was shown with a wrong decimal point.
- **tfmd.** Numbers are exact decimals: `0.1 + 0.2` is `0.3`. Money has a fixed number of places and is never rounded for you; a value
  with too many is the error `sys.data.scale`. A number is rounded only when it is shown.
- **Loosen.** `round(x, n)` in the program, where you want it.

### Dates that are numbers that are text

- **The risk.** A day number, a text that looks like a number, and a date were the same thing until a report added 30 to a date.
- **tfmd.** A value read from a `date` field is a date: arithmetic on it stops with `value.wrong_kind` and names `add_days`,
  `days_between`, `day_number` and `iso_date`. Dates compare as dates, and text that is not a date has no order with a date.
- **Loosen.** (Removed in names stage 2 part B: `$LEGACY_FORMS` is a compile error, B0263; what follows describes the old mode.) `$LEGACY_FORMS` at the top of a program made dates and scaled numbers read and write in the old forms. It reads and writes every
  value and subvalue in the old forms. Treat it as a bridge while you move the program to the stored forms.

### One admin login that everybody shared

- **The risk.** A shared `SYSPROG` or `dba` password, no way to say who did what, and a person who left still had it.
- **tfmd.** There is no shared admin account. Each administrator signs in as themself, with a second factor (an authenticator app). To
  administer they **enter admin mode**: a separate second password and a current code, for a window of 15 minutes. Five wrong tries lock admin
  mode for 15 minutes. Admin mode is an audit entry from start to end. A token is never admin.
- **Loosen.** The length of the window is a setting of the system (`elevate_window_seconds`), changed in admin mode.

### Closed until opened

These are also off as delivered. An administrator turns each on, and each change is audited:

| Capability | Off as delivered | Turn on |
|---|---|---|
| API tokens | the person's `api` flag, the database's `api_enabled` | `tfmd user api NAME on`; `tfmd db api DB on` |
| AI agents (MCP) | the person's `ai` flag, the database's `ai_enabled`; read-only by default; writes need a person's approval | `tfmd user ai NAME on`; `tfmd db ai DB on` |
| The built-in AI helper | no provider; the database's switch; a person's `ai` flag | [ai-helper.md](ai-helper.md) |
| Users reading raw records | `users_read_raw` | [security.md](security.md) (section 4) |
| Published applications | `apps_enabled`, and an audience for each app | [studio.md](studio.md) |
| Printing | an empty list of printers | `tfmd report printers --db DB --add QUEUE --name TEXT` |

---

## 3. How to convert

These steps are in the order to do them. Each says what it changes and what it never does. The sample is the one of chapter 18; the
steps are the same for yours. **The old files are never changed**: an import opens them read-only, and the program converter works on
the files you name and only writes when you say `--write`.

1. **Take stock.** List the files, their dictionaries, the programs, the saved sentences and paragraphs, who uses them, and what
   runs at night. Back up everything. *Changes: nothing. Never: anything for you.*

2. **Make a database.** `tfmd db create shop --data-dir DIR`. It makes the database, its key and its audit file. Keep the master key
   away from the data. *One database holds the files of one application and the people who use it.*

3. **Look at the data.** `tfmd dump --sd FILE` prints what an import would store, and writes nothing.

   ```
   tfmd dump --sd work/sd/ORDERS
   ```

   ```
   {"id":"O1","fields":[[["C1001"]],[["21276"]],[["OPEN"]],[["BIKE-R56"],["HELMET-L"]],[["1"],["2"]],[["44999"],["3500"]]]}
   {"id":"O2","fields":[[["C1001"]],[["21284"]],[["PAID"]],[["LOCK-U"]],[["3"]],[["1995"]]]}
   ...
   ```

   Check the **text**. If the old system stored single-byte text (Latin-1), say `--from latin1`; a file in another code page comes out
   wrong without a warning, so look first. A record that already holds one of tfmd's mark bytes is skipped and named. Two ids that
   are one id in NFC form are refused until you decide (`--merge-nfc-equal`, which keeps the last and loses the data of the others).
   [importing-from-sd.md](importing-from-sd.md) has each message. *Changes: nothing.*

4. **Decide what the import cannot make.** The import describes each dictionary `D` item as a stored field of text, number or date.
   It cannot make a **reference** or an **encrypted** field. `tfmd catalog drop FILE FIELD --db DB` removes a described field, but the position is
   never given to a second field, so the described position cannot become either. For each
   position that should be one of those, leave its item out of a copy of the dictionary, and describe the position yourself after
   the import (chapter 18, section 18.4). *Never: guess that a field is a reference. `tfmd catalog suggest` proposes references from
   the data, and applies none.*

5. **Import with the dictionary, after a dry run.** `--dry-run` prints the report and writes nothing; the same command without it
   imports.

   ```text
   tfmd conv --dry-run --dict DICTIONARY SOURCE
   tfmd conv --key-file KEY --data-dir DIR --dict DICTIONARY SOURCE --into DATABASE
   ```

   What the import converts, and what it keeps:

   | In the SD dictionary | In tfmd |
   |---|---|
   | `D` at position n | one stored field at position n, named after the item (dots become `_`) |
   | `MDn` | `number(n)`; the stored integer `1250` becomes `12.50`. `MD0` is `integer` |
   | `D`, `D2`, `D4/`... | `date`; a day number becomes `YYYYMMDD` (day 0 is 31 December 1967) |
   | `MT` | `time` (seconds become `HHMMSSCC`) |
   | `MCU`, `MCL`, `MCT` | `text` with a display pattern `upper`, `lower` or `title` |
   | any other conversion | `text`, with the conversion kept as a `legacy conversion` pattern, and a review line |
   | `S` / `M`, association | `single` / `multi`; a **group** for two or more multivalued items of one association |
   | `I` (calculated) | a **computed field** marked `needs review`, with the expression kept as written. One that does not compile is kept with its error and reported |
   | `PH`, `X`, `A`, `S`, `C`, and `L` | listed in the report, never created |
   | `TRANS(...)` in an `I`, and an `L` item | a **reference suggestion** in the report |
   | a value that does not convert | **kept exactly as it was**, counted, and invalid until you fix it |

   *Never: reject a record, round a value, enforce a rule, or drop a calculated item.* Every imported field is **unchecked**. The exit
   status is 0 when every record was written, 1 when any was skipped or merged, and 2 for a refusal.

6. **Read the review.** The report ends with the items that need a person: renames, a conversion with no direct equivalent, a field
   that the dictionary calls single valued and the data does not, values that did not convert, merged ids. Nothing in it has been
   applied.

7. **Describe the rest, and turn checking on.** `tfmd catalog ref` makes a reference with its name each way; `tfmd catalog computed`
   rewrites a formula so that it names its fields; `tfmd catalog field ... --encrypted` seals a field and the values already in it.
   `tfmd catalog check` lists every value that does not fit. Fix the data, and then `tfmd catalog checked FILE FIELD --db DB` for each clean
   field. In this build a formula over the values of a group, and a formula through a reference, do not evaluate; use the reference in a
   query (`CUSTOMER.NAME`) or compute in a program.

   ```
   tfmd catalog ref ORDERS CUSTOMER CUSTOMER --reverse ORDERS_PLACED --pos 1 --data-dir work/data --key-file work/data/system.master --db shop
   ```

   ```
   {"file":"ORDERS","field":"CUSTOMER","id":6,"pos":1}
   ```

   *Never: change a value for you.*

8. **Convert the sentences.** `tfmd query convert 'SENTENCE'` writes the sentence that gives the **same records as before**, with a
   note for each change, and opens no database. It does not rename dotted names or group a mixed `AND` / `OR`; the query refuses
   both and says what to write.

   ```
   tfmd query convert 'LIST ORDERS WHERE EVERY LINE_QTY > 1'
   ```

   ```
   LIST ORDERS WHERE (EVERY LINE_QTY > 1 OR LINE_QTY IS EMPTY)
   note: at character 18: EVERY LINE_QTY > 1 is now (EVERY LINE_QTY > 1 OR LINE_QTY IS EMPTY), which keeps the old meaning (true when there is no value). The plain `EVERY LINE_QTY > 1` is now false for a record with no value of LINE_QTY: use it when that is what you meant
   ```

   Convert a sentence once. A sentence already written in the new forms is not old, and converting it changes it.

9. **Convert the programs.** Work on a copy. `tfmd basic convert PATH...` shows each edit and writes nothing; `--write` writes, and
   a rewrite that would add an error is not written. Then `tfmd basic fmt --write` sets the layout and the lower case.

   ```
   tfmd basic convert work/bp | tail -11
   ```

   ```
   3 file(s), 41 rewrite(s) (nothing written: add --write), 6 item(s) left for a person
     @ variable               rewritten     4   left     0
     COMMON                   rewritten     0   left     1
     CRT / DISPLAY            rewritten    11   left     0
     EQUATE                   rewritten     1   left     0
     GOSUB                    rewritten     1   left     0
     OCONV / ICONV            rewritten     6   left     2
     PRECISION                rewritten     0   left     1
     dotted name              rewritten    12   left     0
     format after a value     rewritten     6   left     0
     matrix (DIM / MAT)       rewritten     0   left     2
   ```

   What it **rewrites** (exactly, from the program text alone): `CRT` and `DISPLAY` to `print`; `EQUATE` to `const`; dotted names
   to `_`; `@VM`, `@DATE`, `@LOGNAME` and the rest to the named values; `OCONV` and `ICONV` with a literal code and a mask after a
   value to `format` and `parse` (a money code such as `MD2` is **listed**, not rewritten: a stored decimal is `format(x, decimals = n)` and
   a scaled integer is `x / 100`, and only you know which; `OCONV(@DATE, 'D4/')` becomes `format(today(), 'date.short')`); substrings to `left` and `mid`; `LOCATE` to `find`; the function `rem` to `mod`; `$INCLUDE` to `use`; a block entered only by
   `GOSUB` to a `subroutine` with `call` (and its `shared` line); old type names. What it **lists** for a person, with the file and line: `COMMON`,
   `DIM` and `MAT` statements, every `PRECISION`, every `GOTO` and a `GOSUB` it cannot turn into a call, `RETURN TO`, a `mod` with a
   negative operand, text compared with `<` or `>` (the order is the collation now), a collection key written with capitals, a
   `CRT` that used headings, pages or print units, and a mask in a variable. It **keeps the old meaning of each line**, not the old
   meaning of your data: see the next step. The same lines are what `tfmd basic check` refuses, with a code you can look up
   (`tfmd basic explain B0201`):

   ```
   tfmd basic explain B0201
   ```

   ```
   B0201 (error): matrices are removed

   DIM, MAT, MATREAD, MATWRITE and the other matrix statements are gone: use a list, a collection or a record value.  `tfmd basic convert` lists each one for a person.

   Example that produces it:
       dim a(10)
       print 1

   Corrected:
       a = list(1, 2)
       print a

   `tfmd basic convert PATH... --write` rewrites this where it can and lists the rest.
   ```

   A lock needs a person's reading too: the converter rewrites a `READU` ... `WRITE` pair with no input between them as a `transaction`, and
   reports every other `READU`, `LOCKED` or `RELEASE` (all refused, B0260), because only you know what the lock protected.

10. **Decide the forms your programs see.** The import changed what the data **is**: a date is `20260401` and an amount is `449.99`.
    An old program that adds to a day number, divides an amount by 100 or calls `iso_date` on a field is wrong for it, and the
    converter's rewrite kept it as it was. tfmd refuses day-number arithmetic on a date with an error that names the functions to use,
    so this is loud. You can write for the stored forms (the answer that lasts), and check the results by hand (`$LEGACY_FORMS` is refused,
    B0263: the converter drops it and lists the arithmetic to check).

11. **Test.** `tfmd basic test` runs a program that begins `test 'name'`, with a frozen clock and a database in memory filled from a file next
    to it, so it never touches real data.

12. **Deploy and promote.** `tfmd project deploy DIR --db DB` checks the whole project (every program compiled, every form and query checked
    against the catalog) and stores it as a candidate; `tfmd deployment promote VERSION --db DB` makes it live. Keep the old system running, compare the
    answers of a few important sentences, and move people over when they agree.

13. **Open up what people need, and nothing more.** Add people with `tfmd user add`, give each a role and grants for each database, and
    turn on tokens, applications or the AI helper only for those who need them (part 2, the table of closed capabilities).

### What the conversion never does

- It never changes the old file or program.
- It never guesses: a value that does not convert is kept and counted; a formula it is not sure of is kept with its error.
- It never enforces a rule on imported data, and it never rounds money.
- It never makes a reference, encrypts a field, takes a lock away or opens a capability. Those are decisions.
- It never turns on the AI helper, API tokens, raw access for users or printing.

### Not built yet, and said so

`EXECUTE` of a sentence in BASIC, a formula over a group or through a reference, permanent saved lists, `@(x,y)` screens and the
terminal interface, SD index files and the `.out` / `BP` directory files (programs are brought in as source text, not by the importer),
passkeys, and scheduled backups. A program that uses one of these stops with `sys.feature.not_yet_available` and the line, or a compile
error that names it. It never does nothing quietly.
