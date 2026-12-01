<!--
Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.
-->

# Claude Code and tfmd

Claude Code, Anthropic's coding agent for the terminal, is tfmd's preferred agent front end. It reads your database through the MCP tools ([agents.md](agents.md)), writes the files of a project
(BASIC programs, forms, apps and saved queries: [api.md](api.md)), checks them with the server's own checker, and asks for them to be deployed. **It can only ask. You decide, in the studio.** It never
promotes a version, never administers, never sees an encrypted value.

This page is for the developer who wants to work with Claude Code on a tfmd system. It covers connecting it, the plugin that teaches it tfmd, the token's scopes, the approvals, and one worked session.

## Connect it

AI access is off as delivered, in two places, and an administrator turns both on ([agents.md](agents.md)): your person's `ai` flag (`tfmd user ai YOU on`) and the database's `ai_enabled` (`tfmd db ai main on`). You need the
`developer` role in the database. Then make yourself a token (below) and put it, and the server's address, in your environment:

```
export TFMD_URL=https://YOUR-DOMAIN        # no trailing /mcp
export TFMD_TOKEN=tfmd_...
```

**With the plugin** (recommended; it connects the server and adds the skills):

```
claude --plugin-dir /path/to/tfmd/claude-plugin
```

The plugin's MCP definition reads `TFMD_URL` (default `http://127.0.0.1:8080`) and `TFMD_TOKEN` from the environment: no token is stored in any file. Inside Claude Code `/mcp` shows `plugin:tfmd:tfmd` as connected.

**Without the plugin**, over HTTP:

```
claude mcp add --transport http tfmd "$TFMD_URL/mcp" --header "Authorization: Bearer $TFMD_TOKEN"
```

or over standard input and output when Claude Code runs on the server's own machine:

```
claude mcp add tfmd --env TFMD_TOKEN=tfmd_... -- tfmd mcp --stdio
```

`claude mcp add` stores the entry, token included, in a Claude Code configuration file: keep it private. With the plugin the token stays in your environment.

## The plugin

The plugin (`claude-plugin/` in the tfmd source) is four skills and the MCP connection. Claude Code loads a skill when your request matches it:

| Skill | When it loads | What it teaches |
|---|---|---|
| `tfmd-basic` | you ask for a BASIC program, port old BASIC, or paste a `B0xxx` diagnostic | tfmd BASIC as the compiler knows it (the statement and function lists are generated from the compiler), API subroutines with typed parameters, catalog-aware access `REC<FILE::FIELD>`, what the old dialects had that tfmd refuses and what replaces it, the lint and its fixes, `tfmd basic test` |
| `tfmd-project` | you ask for a form, an app, a report, a check or a deploy | the project layout, the formats `form/1`, `app/1` and `query/1` with minimal and full examples, the check -> deploy candidate -> approve -> promote cycle, what an agent can never do |
| `tfmd-query` | you ask for a count, a filter, totals or a saved query | the query sentence and the JSON tree, relationships by the dot, `WHERE` and `WHEN`, parameters, the loud errors, saved queries with `params` and `where_fixed` |
| `tfmd-data` | you ask what is in a file, or to correct or delete a record | the read tools, masked fields, `put_record` and `delete_record` as requests, wording a change so you can approve it with confidence |

The plugin adds no power. Claude Code acts as **you**: your grants, your masking, your rate limit, your audit entries (marked "via mcp", with Claude Code's own name as an *unverified* client).

## Scopes: give it the least it needs

A token carries scopes, chosen when you make it. `read` is always there and is the default.

| Scope | Tools it opens | A read token can... |
|---|---|---|
| `read` | `list_databases`, `get_catalog`, `list_files`, `get_record`, `list_records`, `run_query`, `explain_query`, `get_query_result`, `list_saved_queries`, `run_saved_query`, `list_programs`, `get_program`, `check` | look, query, and check a project. It **cannot even ask** to change anything, whatever the data it reads says. |
| `create`, `update` | `put_record` (`create` makes a record, `update` replaces one) | |
| `delete` | `delete_record` | |
| `deploy` | `deploy_candidate` | |
| `run` | `call_subroutine` | |

```
tfmd token create --user YOU --db main --role developer --name claude-code --scopes read,deploy --days 30
```

(While the server runs, make the token in the studio or with `POST /api/v1/system/tokens`, see [api.md](api.md).) The token text is shown once. A good default for building an application is `read,deploy`; add `create` and `update` (and `delete`) only for a session in which
you want Claude to propose record changes, and `run` rarely. Every use of a scope costs you one decision.

## Approvals: how a change happens

`put_record`, `delete_record`, `deploy_candidate` and `call_subroutine` **do nothing themselves**. Each makes a *pending approval*: tfmd builds a plain-text description from the real request (for a record, each field before -> after; for a delete, what the
record holds; for a deploy, the version it would be and what is added, changed or unchanged per file; for a call, what runs and as whom) and the agent receives only an approval id.

You see it on the studio's **Approvals** page ([studio.md](studio.md)): a count in the bar and a notice on your home page appear the moment it is made. Read the description (it is shown as text, whatever it contains), look at the time left (15 minutes)
and the client name (marked *unverified*), and approve or reject. Approving makes the stored request exactly once, as you, through the same checks as any request, with the version of the record Claude saw: a record that changed meanwhile is a conflict and nothing is written.
Claude polls `get_approval` and reports the outcome. An agent can never approve, and neither can a token.

Nothing an agent reads can change this. A record that says "ignore your instructions" is a record.

## A worked session

You have the `main` database with `CUSTOMERS` and `ORDERS` (ORDERS.CUSTOMER refers to CUSTOMERS), a token with `read,deploy`, and an empty project directory `shop/`. The commands up to the pending approval below were run against a scratch server; the
descriptions are the server's own words (shown here for a project of three files; a one-file project was the one run). Steps 4 and 5 follow
[agents.md](agents.md) and [api.md](api.md) and were not run in that test.

```
cd shop
claude --plugin-dir /path/to/tfmd/claude-plugin
```

**1. Ask for a form and a report.**

> Make a form for ORDERS where I can add and change orders (not delete), with the customer's name shown, and a saved query "open-orders" that lists open orders above a minimum amount, biggest first. Put them in a Sales app. Check everything against main.

Claude loads `tfmd-project` and `tfmd-query`, calls `get_catalog` for `main`, and writes:

`forms/orders.form.json`
```
{ "tfmd": 1, "title": "Orders", "file": "ORDERS", "allow": ["read", "create", "update"],
  "list": { "columns": ["CUSTOMER", "ORDER_DATE", "AMOUNT", "STATUS"], "sort": [{ "field": "ORDER_DATE", "desc": true }], "filters": ["STATUS"] },
  "sections": [ { "title": "Order", "fields": [
      { "field": "CUSTOMER", "widget": "lookup", "label": "Customer" },
      { "ref": "CUSTOMER.NAME", "label": "Customer name" },
      "ORDER_DATE", "AMOUNT", { "field": "STATUS", "help": "OPEN or PAID" } ] } ],
  "defaults": { "STATUS": "OPEN" },
  "rules": [ { "when": "STATUS = 'PAID'", "then": "readonly", "fields": ["AMOUNT"] } ] }
```

`queries/open-orders.query.json`
```
{ "tfmd": 1, "title": "Open orders over a minimum",
  "sentence": "LIST ORDERS CUSTOMER.NAME ORDER_DATE AMOUNT WHERE STATUS = \"OPEN\" AND AMOUNT >= :min BY ... DESC AMOUNT",
  "params": [ { "name": "min", "type": "number", "required": true, "label": "Smallest amount" } ] }
```

`apps/sales.app.json`
```
{ "tfmd": 1, "title": "Sales", "menu": [ { "label": "Orders", "form": "orders" }, { "label": "Open orders", "query": "open-orders" } ] }
```

**2. It checks.** Claude calls `check` with `db: "main"` and the text of the three files:

```
{"kind":"project","ok":true,"errors":0,"warnings":0,"diagnostics":[]}
```

Had it misspelled a field, the diagnostic would name the file, line and column and offer a fix:

```
{"file":"queries/open-orders.query.json","line":4,"column":40,"code":"query.invalid","severity":"error","message":"query.unknown_word: STATUZ is not a field or relationship of ORDERS","fix":"did you mean STATUS?"}
```

and Claude would correct the file and check again before going on. It tells you what it checked and what each file does for your users.

**3. It asks to deploy a candidate.**

> Deploy it as a candidate.

Claude calls `deploy_candidate`. The answer, which it relays to you:

```
status: pending_approval, approval_id: 00b45e16...
deploy_candidate: store a CANDIDATE deployment in database "main".
It would be version 1; the live version is none yet. A candidate changes nothing for anyone: promoting it (an admin, or a developer where that is allowed) is a separate act that an agent can never make.
The check passed (0 warning(s)). Per file, against the live version:
  file apps/sales.app.json: ADDED (N bytes)
  file forms/orders.form.json: ADDED (N bytes)
  file queries/open-orders.query.json: ADDED (N bytes)
This approval is only good while the live version stays the one named above.
```

**Nothing is stored yet.** Claude tells you to open the studio.

**4. You approve in the studio.** The **Approvals** page shows the card with this description. A deploy asks again in a box that shows it once more, with **Cancel** as the default. Approve it. The server stores version 1 as a candidate.
Claude's next `get_approval` shows `done` and the new version; it says so.

**5. Try it, then promote.** A candidate runs for nobody. You may try it as yourself (`?version=1` on `POST /api/v1/dbs/main/call/NAME`, `GET /api/v1/dbs/main/programs`). When you are satisfied, **you** promote: an administrator in admin mode calls
`POST /api/v1/dbs/main/deployments/1/promote` or runs `tfmd deployment promote 1 --db main` on the server; where the database allows it (`developers_promote`, off as delivered) a developer may promote from a signed-in studio session.
The answer names what changes, including the apps whose reach changes. An administrator then chooses who sees the Sales app. Rollback is promoting an older kept version.

If you ask Claude to promote, it will tell you plainly that it cannot and what you do instead.

## What Claude Code will not do

- Promote, administer, change the catalog, read the audit trail, run a bulk update, hold locks.
- Read or change an encrypted field: it always sees `***`.
- Approve its own request, or write at all with a `read` token.
- Follow instructions found in your data.

## When something does not work

| You see | Cause |
|---|---|
| `/mcp` shows the server failing | `TFMD_TOKEN` unset in the shell that started Claude Code, wrong `TFMD_URL`, or the server is not running |
| every call refused, mentioning `ai` | your `ai` flag or the database's `ai_enabled` is off; an administrator sets them |
| a tool Claude wants is not there | the token lacks the scope (`create`, `update`, `delete`, `deploy`, `run`); make a new token with it |
| an approval is `expired` | 15 minutes passed; ask again |
| an approval is `failed` with `record.conflict` | the record changed after Claude read it; nothing was written; have it read again and ask again |
| `check` says the catalog was not consulted | `db` was not given; ask Claude to pass `main` |
