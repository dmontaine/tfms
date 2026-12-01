Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# Importing a file from SD

tfmd does not open an SD data file as it is. SD (and QM) store the field, value and subvalue separators as the byte values 251 to 255,
and text as single bytes; tfmd uses the control characters 0x1A and 0x1C-0x1F as separators and stores text as UTF-8. So a file is
**imported**: read, converted, and written as a new tfmd database. The SD file is never changed (it is opened read-only).

Two commands do this work. Both open a database, so both follow the **one owner** rule: with `tfmd serve` running on that data
folder, `conv --into` and `dump` of a served database are refused (`... is in use by another tfmd process (pid N, tfmd serve): use
the API, or stop that process`; the `dump` message currently begins `... is damaged:`, which is misleading - nothing is damaged).
Importing into a **new** database that the server does not have is always possible.

```
tfmd conv [--from utf8|latin1] [--key-file FILE] [--dict <dictionary> [--format json]] <source> <target>
tfmd conv [--from utf8|latin1] [--key-file FILE] <source> --into <database> [--file NAME] [--dict <dictionary> [--format json]]
tfmd conv --dict <dictionary> --dry-run [--format json] [--file NAME] <source>
tfmd dump [--key-file FILE] [--file NAME] <database>
tfmd dump --catalog [--key-file FILE] <database>
tfmd dump --sd [--from utf8|latin1] <file>
```

The examples use the small SD files kept with the project's tests; use your own file's directory instead (an SD hashed file is a
directory holding `%0` and `%1`).

## Look first: `tfmd dump --sd`

`dump --sd` converts in memory and prints one record per line in tfmd's JSON form. Nothing is written, so it is the safe way to see
what an import would do:

```
tfmd dump --sd /path/to/plain
```

```
{"id":"10","fields":[[["ten"]]]}
{"id":"100","fields":[[["hundred"]]]}
{"id":"9","fields":[[["nine"]]]}
{"id":"P8","fields":[[["upper"]]]}
{"id":"id with space","fields":[[["v"]]]}
```

Read the three nested lists as field, value, subvalue: `[[["fine"]],[["two"]]]` is two fields, each with one value.

## Import: `tfmd conv`

```
tfmd conv --key-file /srv/mydata/system.master /path/to/plain /srv/mydata/plain
```

```
read 13, written 13, skipped 0
```

The target is a **new** database named by the path (`/srv/mydata/plain.tfmd` with its `.key`, `.audit` and `.wal-archive`). The
`--key-file` is the installation's master key (without it, `conv` makes `<target>.master` for you and says so). Importing over an
existing target is refused (`plain already exists`, exit 2).

### Import into a database you already have: `--into`

Without `--into`, each SD file becomes **one new database holding one file**. To bring several SD files into one database, say
which database and (if you do not want the source's own name) what to call the file:

```
tfmd conv --key-file /srv/mydata/system.master /path/to/plain --into /srv/mydata/main
```

```
read 13, written 13, skipped 0
```

```
tfmd conv --key-file /srv/mydata/system.master /path/to/plain --into /srv/mydata/main --file OLDPLAIN
```

```
read 13, written 13, skipped 0
```

Notes from the runs:

- `--into` takes the database's **path without `.tfmd`** (`/srv/mydata/main`), not a name plus `--data-dir`; `--data-dir` is not a
  `conv` option (it prints the usage line). The usage text does not yet list `--into`.
- The file is named after the source (`plain`) unless `--file NAME` says otherwise. Importing under a name the database already has is
  refused: `d1/main already has a file named plain` (exit 2). A path that is not a database is refused:
  `d1/nodb is not a tfmd database`.
- The imported records are queryable at once, **by position, before any description**: `LIST plain F1` listed them. Describe the file
  afterwards with `tfmd catalog define` (which adopts it; [catalog.md](catalog.md)), then `tfmd catalog field`.
- The server must be stopped, because `--into` writes into a database.

Exit status: 0 when every record was written, 1 when any was skipped or merged (the rest are still written), 2 for a refusal or an error.

## Ids that are one id in tfmd

tfmd writes an id in its **NFC** form and finds a record by either spelling: an accented letter typed as one character and the same
letter typed as a plain letter plus a combining accent are the same id. SD stores them as two records. Imported as they are, the
second would replace the first and one record would be lost without a word, so `conv` does not do that. This is shown with the ids
`caf` + `U+00E9` and `cafe` + `U+0301`; `conv` spells every non-ASCII character as `\u{hex}`, because the two look alike on a screen:

```
tfmd conv --key-file k.key /path/to/customers /srv/mydata/customers
```

```
refused: in the data the ids cafe\u{301} and caf\u{e9} are one id in tfmd (ids are kept in NFC form), so their records would become one
nothing was imported: 1 group(s) of ids would merge. Look at them in the source, or run again with --merge-nfc-equal to merge them (the record of the last id of each group is kept and the data of the others is lost)
```

Every such group is named, nothing is created and the exit status is 2. Look at the records in the source; if they really are one
thing, give `--merge-nfc-equal` (with or without `--into`):

```
merged: in the data the ids cafe\u{301} and caf\u{e9} are one id in tfmd (ids are kept in NFC form): the record of caf\u{e9} was kept, the data of cafe\u{301} was not
read 13, written 12, skipped 0, merged 1
```

The record of the **last** id of a group in byte order is the one kept, and the others' data is **not** carried over. Each merge is
printed (and, with `--dict`, listed in the report's review section) and the exit status is 1, as for a skip. The same rule applies
to the ids of a dictionary file given with `--dict`.

## What is converted

| In the SD file | In tfmd |
|---|---|
| Field, value and subvalue marks (bytes 251-255) | the tfmd marks (0x1C-0x1F, text mark 0x1A); shown in the JSON form as the three nested lists |
| Text | UTF-8. By default the source is read as UTF-8 already; `--from latin1` converts single-byte (ISO 8859-1) text to UTF-8 |
| Record ids | kept; they must be valid text. tfmd keeps an id in NFC form (see [Ids that are one id in tfmd](#ids-that-are-one-id-in-tfmd)) |
| The next sequential id | becomes the file's counter (`SEQUENCES`): the first record the API creates gets that id, as it would have in SD |
| The case-insensitive-ids flag, the no-resize flag, the number of records at import | not kept (the file's record is a name, a keyspace and what the catalog adds) |
| A trigger name | **not kept**, and reported: `trigger NAME is not kept: the catalog does not store a trigger name (it is named here only)` - tfmd does not run an SD trigger, and the file's record has nowhere to hold the name |

## What is reported, not converted

`conv` never drops a record silently. A record it cannot convert is **skipped** and named on standard error with the reason:

```
tfmd conv --key-file k.key /path/to/latin1 l_default
```

```
skipped caf\xe9-id: the id is not valid UTF-8 (byte 4)
skipped l1: the record is not valid UTF-8 (byte 4)
skipped l2: the record is not valid UTF-8 (byte 1)
read 5, written 2, skipped 3
```

Exit status 1. The fix is the right `--from`:

```
tfmd conv --key-file k.key --from latin1 /path/to/latin1 l1
```

```
read 5, written 5, skipped 0
```

```
{"id":"café-id","fields":[[["Français"]],[["naïve"]]]}
{"id":"l1","fields":[[["café"]]]}
...
```

(`dump` of that database; a file in a code page other than ISO 8859-1 comes out wrong without any warning, because every byte
sequence is a valid ISO 8859-1 text. Check with `dump --sd --from latin1` first.)

An id that breaks tfmd's one id rule (no control character, no invisible or direction-control character, no leading or trailing space,
at most 255 bytes here) is skipped too, as `skipped  id: the id breaks the id rule: a record id does not start with a space`, so no id
enters the database that `tfmd db check-ids` would then report. (In SD an id with a trailing space or a tab is a different record from
the one without; rename it in the source to import it.) The `catalog ref` commands the dictionary import suggests name the reverse in the
`_` form (`ORDERS_CUSTOMER`), as names hold no dot.

A record that already holds a byte tfmd uses as a mark (0x1A, 0x1C-0x1F) in its text is skipped too, because the mark would be
mistaken for a separator:

```
skipped m\x1a3: the id holds byte 0x1a, which tfmd uses as a mark
skipped m2: the record holds byte 0x1c, which tfmd uses as a mark
skipped m4: the record holds byte 0x1f, which tfmd uses as a mark
read 5, written 2, skipped 3
```

Compiled code in an SD dictionary's I-type records is dropped and rebuilt: `compiled code dropped from 2 I-type record(s): tfmd
compiles them again`.

## Importing with the dictionary: `--dict`

Without `--dict`, `conv` copies the data as it is: dates stay day numbers and money stays scaled integers, as text, and you describe
the file yourself with `tfmd catalog field` ([catalog.md](catalog.md)). (An SD dictionary file imported like a data file arrives as
an ordinary file of records: `{"id":"AMT","fields":[[["D"]],[["2"]],[["MD2"]],[["Amount"]],[["10R"]],[["M"]],[["LINES"]]]}`.)

With `--dict DICTIONARY` (the SD dictionary file of the data file, read the same way and read-only) `conv` does two things:

1. it **describes the imported file in the catalog**, from the dictionary's items;
2. it **converts the values** of the fields the dictionary types, so they are valid for the types it chose.

Every imported field is **unchecked** (imported data is never rejected): `tfmd catalog check` reports what does not fit, and
`tfmd catalog checked` turns enforcement on field by field ([catalog.md](catalog.md)). Nothing is enforced, rounded or guessed.

```
tfmd conv --dict /path/to/dict /path/to/plain /srv/mydata/main
tfmd conv --dict /path/to/dict /path/to/plain --into /srv/mydata/main [--file NAME]
tfmd conv --dict /path/to/dict --dry-run /path/to/plain
```

`--json` makes the report one JSON document on standard output (text about skipped records and notes then go to standard error).
`--dry-run` makes the same report and **writes nothing**: no database is opened or created (the target or `--into` is only named in
the next-steps lines), and the I-type verdicts come from the catalog's own compiler, run against a scratch catalog with no data
that exists in the temporary directory for the length of the run. The exit status is as for a real import: 0, 1 when records were
skipped or merged, 2 for a refusal.

### What each item becomes

| SD dictionary item | In tfmd |
|---|---|
| `D` at position n | **one** stored field at position n (see below), named after the item |
| `D` at position 0, other than `@ID` | the name of the id (`@ID` only gives the id column its heading; the id is headed `ID`) |
| conversion `MDn` (or `MDnm`) | `number(n)`: stored integers become decimals with that many places; `MD0` is `integer` |
| conversion `D`, `D2`, `D4`, `D/`, `D2/` ... | `date` (a style option is kept as a display pattern `legacy conversion: D2/`) |
| conversion `MT` (or `MTS`) | `time` |
| conversion `MCU`, `MCL`, `MCT` | `text` with the display pattern `upper`, `lower`, `title` |
| any other conversion (`G1*1`, `MR2,`, `DY`, ...) | `text` with the display pattern `legacy conversion: <the conversion>`, and a review line |
| no conversion | `integer` or `number` when the format is right-justified (`10R`) and every value is written as such a number (no leading zeros or plus sign); otherwise `text` |
| flag `S` / `M` | `single` / `multi` (`multi2` when records hold subvalues); checked against the data, and where they disagree the dictionary wins and a review line says so |
| association name | a **group**, when two or more multivalued fields share it |
| a multivalued field whose records hold subvalues and that is in no group | the only member of a **new group** named `FIELD.ROWS` (`FIELD.ROWS_` when that name is already taken): its values are the group's rows and its subvalues a list inside each row; a note says so, the data is unchanged. The import never creates a `multi2` field outside a group |
| heading, format width | the field's heading and width |
| `I` (calculated) | a **computed field** marked `needs review`, with its expression kept as SD wrote it; the catalog compiles it, and one that does not compile is **kept with its error and reported**, not dropped |
| `L` item, and `TRANS(file, @RECORD<n> ...)` inside an `I` | a **ref suggestion** in the report (never created) |
| `PH` phrase | **listed** in the report with its text (never created: it is a sentence fragment, not a saved query) |
| `X`, `A`, `S`, `C` and a `D` whose position is not a number | **listed** as not created, with the reason |

**One stored field per position.** When several `D` items name one position, the one whose typed conversion (`MDn`, `D`, `MT`)
converts **every** value of the data is the stored field; if none does, the first by id. Every other item on that position becomes a
**computed field whose expression is the field's name** (marked `needs review`, listed as "kept as a computed view of FIELD"), with
its own heading and, where it maps, its own type and display pattern; a conversion that does not fit the field's stored form keeps
the field's type and records the conversion as a `legacy conversion` pattern. An item identical to the field in conversion and
heading is not created and is listed as a duplicate. The catalog never receives a second stored field for a position.

**Names.** A name must be letters, digits, `.` and `_` and must not be a query keyword or look like a position: `CUST-NO` becomes
`CUST_NO`, `TOTAL` becomes `TOTAL_`, each with a review line.

### How values are converted

| Field's conversion | Stored in SD | Stored in tfmd |
|---|---|---|
| `MD2` | `1250`, `-5`, `0` | `12.50`, `-0.05`, `0.00` |
| `MD4` | `123456` | `12.3456` |
| `MD0` | `42`, `007` | `42`, `7` |
| `D` | `0`, `-1`, `20899` | `19671231`, `19671230`, `20250320` (the stored form of a date, `YYYYMMDD`; SD day 0 is 31 December 1967; leap days come out as themselves) |
| `MT` | `3600`, `86399` | `01000000`, `23595900` (the stored form of a time, `HHMMSSCC`; shown as `01:00:00`, `23:59:59`) |

- Each **value** of a multivalued field (and each subvalue) is converted on its own; an empty one stays empty.
- A value that does **not** convert (`n/a` in an `MD2` field, `4.5` in an `MD0` field, a day number beyond year 9999, `90000`
  seconds) is **kept exactly as it was** and counted; it is then an invalid value that `tfmd catalog check` reports. A value is
  never rounded: `MD23` (two decimals shown, three stored) becomes `number(3)` and keeps the third decimal, with a review line.
- The report counts, per field, the values **converted**, the values **kept as is**, and how many `catalog check` would call
  invalid.

(The conversions above are exercised by the project's tests on data built in memory; the binary examples below use the SD files
kept with the tests, whose data is text, so their `AMT` values do not convert.)

### The report

A real import of the test files:

```
tfmd conv --dict /path/to/dict /path/to/plain main
```

```
made master key file main.master (a development convenience: it opens every database made with it, so keep it safe)
dictionary import of plain from /path/to/dict
data: read 13, written 13, skipped 0
summary: 2 field(s), 0 group(s), 3 computed field(s) needing review (0 of them views of a field), 2 item(s) not created, 0 ref suggestion(s)
fields created (described, none enforced):
  NAME pos 1 text single from NAME: no conversion and not right-justified: text
  AMT pos 2 number(2) multi from AMT: MD2: stored integers become decimals with 2 place(s); 0 converted, 4 kept as is, 4 not valid for number(2)
computed fields (all marked needs review):
  DBL number(2) from DBL: I-type; MD2: stored integers become decimals with 2 place(s) = SUM(@RECORD<2>) * 2; compiles
  SHORT text from SHORT: I-type: no conversion = @RECORD<1>[1,3]; does not compile (B0191: the substring s[...] is removed: write left(s, n) or mid(s, start, n); `tfmd basic convert` rewrites it (in: @RECORD<1>[1,3])); kept with its error
  UPNAME text from UPNAME: I-type: no conversion = UPCASE(@RECORD<1>); compiles
not created:
  NOTE (X): X holds free data; A, S and C are not used by tfmd; nothing is created for it
  SHOW (PH): a phrase (a sentence fragment, not a saved query) is listed, not created; its text: NAME AMT
notes:
  @id (position 0) is the id column's heading ("zzd"): the id is headed ID
  the association LINES has one multivalued member (AMT): no group was made
review (3 item(s) need a person):
  NAME is single valued (S) in the dictionary but 2 record(s) hold several values (e.g. p10, p7): it stays single; change it with `tfmd catalog field` if the data is right
  NAME is single valued (S) but 1 record(s) hold subvalues
  AMT: 4 value(s) did not convert and were left as they were (e.g. p1: "b1"; p1: "b2"; p1: "b3"): they are invalid until fixed
catalog check: 13 record(s), 4 value(s) that do not fit their field's type
  e.g. plain p1: AMT holds 'b1', which is not a valid number(2)
  e.g. plain p1: AMT holds 'b2', which is not a valid number(2)
  e.g. plain p1: AMT holds 'b3', which is not a valid number(2)
  e.g. plain p4: AMT holds 'x', which is not a valid number(2)
next steps:
  tfmd catalog check plain   (every value that does not fit its field, by field) --db main
  tfmd catalog checked plain NAME   (turn enforcement on for a field that reports no violation; imported fields arrive unchecked) --db main
  read the review items, the computed fields marked needs review, and the ref suggestions above; none of them was applied for you
```

The sections: **fields** (each with its type, why, and its conversion counts), **groups**, **computed fields** (each with whether it
compiles), **not created** (each item and why), **ref suggestions** (each with the `tfmd catalog ref` line that would make it, for a
person to read), **notes**, **review** (what needs a person: renames, S / M disagreements, legacy conversions, values that did not
convert, merged ids, changes the catalog refused), the **catalog check** line (in a dry run it is counted from the converted values
and says so), and the **next steps**. The `--json` document has the same parts as `file`, `dictionary`, `dry_run`, `data`, `summary`,
`fields`, `groups`, `computed`, `not_created`, `suggestions`, `notes`, `review`, `check`, `stopped` and `next_steps`.

Then, as the report says (server stopped, `--data-dir .` for a database in the current directory):

```
tfmd catalog check plain --data-dir . --key-file main.master --db main
```

```
catalog check plain: 13 record(s), 4 violation(s)
  AMT: 4 invalid
  e.g. plain p1: AMT holds 'b1', which is not a valid number(2)
  ...
```

```
tfmd catalog checked plain NAME --data-dir . --key-file main.master --db main
```

```
{"file":"plain","field":"NAME","checked":true}
```

A dry run of the same, which writes nothing (the first lines; the rest is the report above):

```
tfmd conv --dict /path/to/dict --dry-run /path/to/plain
```

```
dictionary import of plain from /path/to/dict (dry run: nothing was written)
data: read 13, written 13, skipped 0
...
catalog check would report 4 value(s) that do not fit their field's type (counted from the converted values)
```

A dictionary that cannot be read is refused before anything is written: `the dictionary: cannot open /nonexistent/%0: No such file
or directory` (exit 2). `--dry-run` and `--json` without `--dict` print the usage (exit 2).

## What is not converted

- Not yet built: `catalog suggest`, which would propose relationships from the data, and a **second look at refs**: the report only
  *suggests* them, and to make one you drop the text field at that position and define the ref ([catalog.md](catalog.md)).
- SD index files and BASIC programs are not imported by `conv` (programs: [basic.md](basic.md)).
- Subfiles other than the data file (`%0` and `%1`) are never opened.

## Check an import

```
tfmd dump --key-file /srv/mydata/system.master /srv/mydata/plain
tfmd dump --catalog --key-file /srv/mydata/system.master /srv/mydata/plain
```

The second prints the file's `file/1` record ([catalog.md](catalog.md)); for `plain`, imported with `--into` a database that had one
file already, it was
`{"id":"plain","fields":[[["{\"tfmd\":\"file/1\",\"name\":\"plain\",\"id\":\"3f9c1d0a5b7e4c28a6d1e09b7f42c5d3\",\"keyspace\":41,\"defined\":false,\"sensitive\":false}"]]]}`:
keyspace 41 (files start at 40), no description of its fields yet. What the SD header held that tfmd does not keep (the number of
records written, the flags, a trigger) is reported by the import and not stored; the next sequential id, when there is one, is the
file's counter.

A database that was damaged or opened with the wrong key is refused with a one-line reason and exit 2 (for example
`... cannot be opened: the master key does not open the key file`).
