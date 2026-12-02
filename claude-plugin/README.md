<!--
WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
Licensed under CC BY-SA 4.0 (the plugin's text, like WebMV's documentation).
Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
-->

# WebMV plugin for Claude Code

Claude Code is WebMV's preferred agent front end. This plugin gives it four skills for working on a WebMV system and connects it to the server's MCP endpoint, so Claude Code can read a database, write
BASIC programs, forms, apps and saved queries, check them, and ask for them to be deployed. **Every change waits for a person's approval in the studio**; an agent never promotes, administers or decrypts.

| | |
|---|---|
| Name, version | `webmv` 1.0.0, shown as "WebMV - Web Multi-value Database" (speaks API v1: `/api/v1`) |
| Licence | The plugin's text is CC BY-SA 4.0, like WebMV's documentation |
| Needs | Claude Code with plugin support (`claude plugin validate` exists in 2.1.x), a running `wmv serve` (or the local `wmv` program for stdio), a developer's API token |

## What is in it

```
.claude-plugin/plugin.json          the manifest (name webmv, version 1.0.0)
.mcp.json                           the WebMV MCP server over HTTP: url and token from the environment
skills/webmv-basic/                 writing and fixing WebMV BASIC; reference.md is generated from the compiler
skills/webmv-project/               programs/ forms/ apps/ queries/, the three JSON formats, check -> deploy candidate -> approve -> promote
skills/webmv-query/                 query sentences, the JSON tree, `->`, WHEN, parameters, saved queries
skills/webmv-data/                  reading and changing records through the MCP tools; wording a change for approval
tools/refresh-reference.sh          regenerates skills/webmv-basic/reference.md (needs python3)
examples/mcp-stdio.json             the stdio alternative as an MCP config file
```

The skills load when the request matches their descriptions (a form, a report, a BASIC error, a record to fix). The plugin's skills appear as `/webmv:webmv-basic` and so on; you rarely need to call them.

## Install (for a developer)

Format followed: Claude Code's plugin manifest and layout as documented at https://code.claude.com/docs/en/plugins-reference (manifest `.claude-plugin/plugin.json`; `skills/<name>/SKILL.md`; `.mcp.json` at the plugin root).

### 1. Make the server ready (once, by an administrator)

AI access is off as delivered, in two places and both must be on:

```
wmv user ai YOU on                     # or PATCH /api/v1/system/users/YOU {"ai": true}, admin mode
wmv db ai main on                      # or PATCH /api/v1/dbs/main/settings {"ai_enabled": true}
```

Only the developer role is served: YOU must hold the `developer` role in the database.

### 2. Make a token for yourself

**Token access is closed as delivered.** A token is made and used only when two switches are on, and both are off until an administrator turns them on: your person's `api` flag (`wmv user api YOU on`) and the database's `api_enabled` setting (`wmv db api main on`). While either is off, making a token is refused and an existing token is refused at every request (`permission.denied` with `reason` `gate` and `gate` `api` for your flag, `api_enabled` for the database); nothing is deleted, and the same tokens work again once the switch is back on. Ask your administrator, and open `api_enabled` only on databases whose programs Claude should reach (see the security guide, "Token access is closed").

**Start with `read` only.** A read token can look at everything you may look at and check a project, and it cannot even ask for a change.

```
wmv token create --user YOU --db main --role developer --name claude-code --days 30
```

(While the server runs, make it in the studio's Tokens page or with `POST /api/v1/system/tokens {"db":"main","role":"developer","name":"claude-code","days":30}`; the token text is shown once.)

Add scopes only for what you want Claude to be able to *ask* for:

| Scope | Opens | Each use costs you |
|---|---|---|
| `read` (always) | `list_databases`, `get_catalog`, `list_files`, `get_record`, `list_records`, `count_records`, `run_query`, `explain_query`, `get_query_result`, `list_saved_queries`, `run_saved_query`, `list_programs`, `get_program`, `check` | nothing |
| `create`, `update` | `put_record` (`create` for a new record, `update` to replace one) | one approval per record |
| `delete` | `delete_record` | one approval per record |
| `deploy` | `deploy_candidate` | one approval per candidate |
| `run` | `call_subroutine` (only one that runs with its caller's rights) | one approval per call |

The two scopes of earlier versions are refused (422 `scope.retired`) and the message names the replacements: the old record scope is `create`, `update` and `delete`, the old subroutine scope is `run`.

For the developer workflow (write a form, check it, deploy a candidate) use `--scopes read,deploy`. Give `create`, `update` or `delete` only for a session where you want Claude to propose record changes. **Give an agent the least it needs.**

### 3. Put the address and token in the environment

```
export WMV_URL=https://YOUR-DOMAIN           # no trailing /mcp; defaults to http://127.0.0.1:8080
export WMV_TOKEN=wmv_...                     # never write it into a file
```

The token is read from the environment each time Claude Code starts; the plugin's `.mcp.json` holds only `${WMV_URL}` and `${WMV_TOKEN}`. If `WMV_TOKEN` is unset the server shows as failing in `/mcp`.

### 4. Load the plugin

Try it for one session, leaving nothing behind:

```
claude --plugin-dir /path/to/webmv/claude-plugin
```

Or install it for good from a marketplace (see https://code.claude.com/docs/en/plugin-marketplaces) once you have put this folder in one. Inside Claude Code, `/mcp` should list `plugin:webmv:webmv` as connected, and `/skills` the four webmv skills.

Check the plugin itself at any time: `claude plugin validate /path/to/webmv/claude-plugin`.

## The stdio alternative

When Claude Code runs on the same machine as the server you can skip HTTP. `wmv mcp --stdio` serves the same tools over standard input and output, takes the token only from `WMV_TOKEN` (never an argument, never a file) and reaches the server over its Unix socket
(`$WMV_SOCKET`, else `/run/wmv/wmv.sock`, which you must be allowed to connect to) or `--port N`:

```
claude mcp add webmv --env WMV_TOKEN=wmv_... -- wmv mcp --stdio
```

`claude mcp add` stores the entry, token included, in a Claude Code config file: keep that file private, or use the example config `examples/mcp-stdio.json` with `claude --mcp-config examples/mcp-stdio.json` so the token stays in your environment.
Do not enable the plugin's HTTP server and a stdio server of the same name together.

## What the plugin does not do

- It does not hold a token. It never writes one anywhere.
- It does not promote, administer, change the catalog, read the audit trail, decrypt, run bulk updates, hold locks or subscribe. The server has no such tool; the skills tell Claude to say so and send you to the studio.
- It cannot make a change happen: a `create` / `update` / `delete`, `deploy` or `run` tool makes a **pending approval** that only you, signed in to the studio, can approve (it expires in 15 minutes).
- It does not add any permission: Claude acts as you, with your grants and masking, rate limits (600 MCP requests a minute per token) and audit entries (marked "via mcp", with Claude Code's own name as an *unverified* client).
- The skills describe WebMV as it is documented today (`docs/`). If the program has moved on, run `tools/refresh-reference.sh` to refresh the BASIC statement and function lists from the compiler:

```
tools/refresh-reference.sh                                  # uses `wmv basic describe --format json`
WMV_URL=http://127.0.0.1:8080 tools/refresh-reference.sh    # or GET /api/v1/basic/reference.json
```

More: [docs/claude-code.md](../docs/claude-code.md) (the user's page), [docs/agents.md](../docs/agents.md) (the agent interface), [docs/studio.md](../docs/studio.md) (the Approvals page).
