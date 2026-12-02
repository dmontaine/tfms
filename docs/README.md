Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# tfmd - The Free Multivalue Database

tfmd is a small database for businesses that cannot afford a database expert. It is a multivalue database, rebuilt as though the idea
had been thought of today: web first, readable BASIC for your own programs, one plain query language, and security switched on from
the start.

This documentation describes what is **built and was run** by 24 November 2026 (version 0.1.0). Anything not built is marked
**Not yet built**. Nothing here is a promise of a date.

## The multivalue idea in plain words

An ordinary database table has rows and fixed columns; a customer with three phone numbers needs a second table. A multivalue
database lets one cell hold a list.

- A **file** holds **records**, each with an **id** (an order number, a customer code).
- A record is a list of **fields**. Each field can hold several **values** (three phone numbers), and each value several
  **subvalues**. That is the whole data model: three levels, always.
- You do not design tables before you store data. Write a record first; describe its fields afterwards in the **catalog**, when you
  want reports.
- The catalog is one list for the whole database: the name, meaning and type of each field, and which fields point at another file
  (a `CUSTOMER` field in `ORDERS` holds ids from `CUSTOMERS`). Because that is declared once, a query can walk across files with the dot:
  `LIST ORDERS CUSTOMER.NAME AMOUNT`. There are no joins to write.

In the program's JSON form a described record is an object of fields by name (a field with several values is a list; a group is a list
of rows). The three levels - fields, values, subvalues - are what is stored, and the positional form shows them as nested lists:

```json
{"id":"C1001","etag":"\"97002d5ab85f1f6c20dfb57691249653\"","fields":{"NAME":"Zürich Bikes","STATE":"CA","SINCE":"2026-01-15"},"masked":[],"invalid":{}}
```

```json
{"id":"C1001","etag":"\"97002d5ab85f1f6c20dfb57691249653\"","fields":[[["Zürich Bikes"]],[["CA"]],[["20260115"]]],"masked":[]}
```

(The second is `?view=raw`, a developer's view; it is also the only view of a file whose fields are not described yet.)

## What is different from older multivalue systems

- Text is UTF-8; `Zürich` has six characters.
- Dates are written `2026-11-23` and money `12.00`, not day numbers and scaled integers (imported SD programs can keep the old forms
  with `$LEGACY.FORMS`: see [basic.md](basic.md)).
- **One owner per database.** Either `tfmd serve` has a database, and everything goes through the API, or you use the command-line
  tools with the server stopped. The program refuses the mixture, so a mistake cannot damage the data.
- A change from the old behaviour is always **loud**: an error that explains itself, never a silently different answer. Mixing `AND`
  and `OR` without parentheses, for example, is an error, not a guess.
- Everything goes through an HTTP / JSON API ([api.md](api.md)); the console in the browser uses only that API.
- Whole-file encryption, per-field encryption and a tamper-evident audit journal are on by default ([security.md](security.md)).

## What is built today

| Area | State |
|---|---|
| Database file: encrypted at rest (SQLCipher), crash-safe, record locks, transactions | built |
| `tfmd db`, `tfmd user`, `tfmd token`, `tfmd serve` (server, sign-in, tokens, roles) | built |
| HTTP API v1 (`/api/v1`): records by name with ETags, transactions, locks, events, audit, queries, catalog | built |
| Web console: sign in, second factor, databases, files, record editor, users, tokens, audit | built |
| Catalog: files (one `file/1` record each), typed fields, relationships, indexes, `checked`, `catalog check` | built |
| Query language: LIST / COUNT / SUM / AVERAGE / MIN / MAX / SELECT, paths, parameters, EXPLAIN | built |
| BASIC: compiler, virtual machine, `tfmd basic run`, `tfmd basic test`, `tfmd basic check / lint / fmt / explain / describe` | built, with gaps ([basic.md](basic.md)) |
| `tfmd conv`, `tfmd dump`: import an SD hashed file, as a new database or into an existing one | built; marks and text only ([importing-from-sd.md](importing-from-sd.md)) |
| `tfmd audit verify`, `GET /dbs/{db}/audit/verify`: check that the audit trail and commit archive are intact | built ([security.md](security.md)) |
| One owner per database: the command-line tools are refused while `tfmd serve` has the database | built ([getting-started.md](getting-started.md)) |
| `tfmd install` with Caddy | built and rehearsed, **not yet tested on a real machine** |
| Three roles (admin by elevation with a second factor, developer, user) | built ([security.md](security.md)) |
| Projects: `tfmd project deploy` (candidates), `tfmd deployment promote`, `tfmd project pull`, `tfmd project check`; forms, apps and saved queries as files | built ([studio.md](studio.md), [api.md](api.md)) |
| The studio: published apps and their forms, the query builder, the sheet view of a file, interface text ready for other languages | built ([studio.md](studio.md), [translating.md](translating.md)) |
| BASIC additions: BYREF (by value is the default), named arguments, interpolation, `try ... catch 'code' as err ... end try`, locals by default with `shared`, typed LOCAL, ENUM / CONST, collections, BETWEEN / IN, routines in place of GOSUB, `tfmd basic convert` | built ([basic.md](basic.md)) |
| Jobs (by hand, every N seconds, daily), bulk updates with undo, computed fields | built |
| MCP tools for AI agents (writes approved by a person), the Claude Code plugin, the Python client | built ([agents.md](agents.md), [claude-code.md](claude-code.md), [python.md](python.md)) |
| The built-in AI helper (ask, explain, BASIC drafting; administrator-chosen provider; the standing text) | built ([ai-helper.md](ai-helper.md)) |

## What is not yet built

- **The storage step**: fields by name in the catalog, groups as declared sub-tables, the stored date forms `YYYYMMDD` /
  `HHMMSSCC`, new encryption keys, the settings registry - a one-time move of each database (being built).
- The table control, code on events, document handling and the report writer (PDF, invoices, labels, letters).
- The terminal interface (`tfmd term`), the scheduler's full calendar, mail and text messages, peers and replication.
- Importing an SD dictionary into the catalog, converting day numbers and scaled money on import, `catalog suggest`, the blind index
  for fast exact search on encrypted fields, scheduled backups and point-in-time recovery, key rotation.
- A language server for editors; Python inside the database.

## The pages

1. [getting-started.md](getting-started.md) - from nothing to a running server on one machine, and the one-owner rule
2. [importing-from-sd.md](importing-from-sd.md) - bringing an SD file in
3. [queries.md](queries.md) - the query language
4. [query-tree.md](query-tree.md) - the same query as data: the JSON form for programs and AI assistants
5. [catalog.md](catalog.md) - describing your data
6. [basic.md](basic.md) - BASIC programs and tests
7. [api.md](api.md) - the HTTP API
8. [security.md](security.md) - what is protected, and how
9. [studio.md](studio.md) - the studio in the browser: apps, forms, the query builder, the sheet
10. [agents.md](agents.md) and [claude-code.md](claude-code.md) - AI agents and the Claude Code plugin
11. [ai-helper.md](ai-helper.md) - the built-in AI helper
12. [python.md](python.md) - the Python client
13. [translating.md](translating.md) - putting the studio into another language
14. [upgrading.md](upgrading.md) - moving a database made by an earlier build: the backup, the dry run, going back
15. [reports.md](reports.md) - list reports: breaks, totals, nested lines; HTML, text and CSV
16. [scheduler.md](scheduler.md) - jobs on a schedule, summer time, overlaps and retries
17. [editors.md](editors.md) - checking BASIC as you type in VS Code, Neovim and Emacs
18. [mail.md](mail.md) - sending mail through the machine's own mail system
19. [limits.md](limits.md) - the limits of the system: records, fields, names, queries, programs; what each is and what happens at it
20. [book/README.md](book/README.md) - the tutorial book, "Introduction to tfmd"
20a. [backups.md](backups.md) - nightly verified backups, retention, restoring to a moment, weekly drills, the recovery kit, off-site
    copies, open backups for learning; not yet built: copies to object storage, key rotation
20b. [cloud.md](cloud.md) - running tfmd in the cloud: provider snapshots and the master key, why tfmd's own backups still matter,
    keeping off-site copies and the kit with another provider
21. [changelog.md](changelog.md) - what changed between releases, as old -> new lists (the one page that keeps the old words)
22. [oauth.md](oauth.md) - signing in for apps: OAuth with PKCE and the device flow, off as delivered
23. [tfmd-for-multivalue-programmers.md](tfmd-for-multivalue-programmers.md) - TFMD for Multi-value Programmers: each traditional feature, what TFMD does instead and how to get the same result; what was unsafe; the steps of a conversion and a worked one

Every example in these pages was run against the built program; the output shown is the output it gave.
