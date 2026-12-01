Copyright (c) Donald Montaine. Licensed under CC BY-SA 4.0.

# Signing in for apps (OAuth)

A desktop or phone app, a spreadsheet add-in, a browser app or an AI agent should never ask a person for their tfmd password, and a
person should not have to copy a token by hand. With **signing in for apps** the app sends the person to **tfmd's own sign-in page**;
the person signs in there, sees which app is asking and what it would get, ticks what they agree to, and the app receives a token
for exactly that. The app never sees the password.

It is **off as delivered**: no app can sign anyone in until an administrator turns it on and registers the app. An install that
never turns it on changes in no way.

This page is for the administrator who registers apps and for the person who writes one. The design rules (and why each exists) are
kept short here; every "never" below is something a test holds.

## Turning it on

Signing in for apps needs the address people reach tfmd at, because every address tfmd puts in a document, a redirect or a page is
built from it - never from what a browser or a proxy says (`Host`, `X-Forwarded-*`).

```
tfmd settings set public_url https://tfmd.example.com
tfmd oauth on
```

`public_url` is `https://HOST` or `https://HOST:PORT`, no path. On a machine of your own, plain `http://127.0.0.1:PORT`
(or `[::1]`, or `localhost`) is accepted too: nothing leaves the machine. `tfmd oauth on` is refused, naming `public_url`, until it
is set; `tfmd oauth off` stops every app's token at once (`403`, `gate: "oauth_enabled"`) and `tfmd oauth on` brings them back
within their lifetimes. `tfmd oauth status` says which. Both are audited.

## Registering an app (a client)

Only an administrator registers apps (`tfmd oauth client ...` on the machine, or `/api/v1/system/oauth/clients` in admin mode);
there is no dynamic registration, and tfmd fetches nothing from outside. A client has:

| Property | Meaning |
|---|---|
| `client_id` | made by tfmd: `tfmdc_` and 22 characters. It is public. |
| authentication | `none` - a **public** client (a desktop or phone app, a browser app, an add-in, an MCP client) - or `secret` - a server-side application whose secret (`tfmds_...`) is shown **once**, stored hashed, and sent as `client_secret_basic` or `client_secret_post` (never in a query string) |
| flows | `code` (the browser flow with PKCE), `device` (for a device with no browser), or both |
| redirect URIs | for `code`: see below |
| databases, audiences | the databases it may ask for, and `api` and / or `mcp` |
| scope ceiling | the most it may ask for (`read` is the delivered ceiling) |
| device scope ceiling | the most a **device** may be given: `read` as delivered, may add `create`, `update`, `delete`, `run`, **never `deploy`** |
| people | optionally, the only people who may use it (default: anyone with a role in one of its databases) |

```
tfmd oauth client add "Sheet add-in" --auth none --flows code --redirect https://addin.example.com/cb --db shop --audience api --scopes read,update
tfmd oauth client add "Terminal" --auth none --flows device --db shop
tfmd oauth client list | show NAME | update NAME ... | disable NAME | enable NAME | remove NAME
tfmd oauth client rotate-secret NAME [--overlap HOURS]
```

A **public client with the device flow** prints a warning: anyone can start a device sign-in with its id, so people must only enter
codes they started themselves. `disable` stops a client's tokens at once (they come back on `enable`); `remove` deletes the client,
every authorization, token, code and refresh token of it. `rotate-secret` ends the old secret **at once**; `--overlap HOURS` (72 at
most, audited) keeps it that long. `update` that lowers a ceiling or drops a database, an audience or a redirect narrows what live
authorizations may do at their next request; raising a ceiling never widens an existing authorization - only a new consent does.

### Redirect URIs, by rule

A redirect URI is registered whole, in one of these forms, and **never** with user information, a fragment or a wildcard:

- `https://HOST/PATH` - matched byte for byte.
- `http://127.0.0.1/PATH` or `http://[::1]/PATH` - a program on this computer. The **port is free** at request time (RFC 8252): the
  request may use `http://127.0.0.1:41233/PATH`. Only the port may differ; `127.1`, `127.0.0.1.evil.example`,
  `127.0.0.1@evil.example`, `[::5:1]`, a longer path or another case never match.
- a private scheme, `SCHEME:/PATH` or `SCHEME://AUTHORITY/PATH` (`vscode://publisher.app/callback`, `cursor://...`, a reversed domain);
  not `http`, `https`, `javascript`, `data`, `file`, `vbscript`, `blob`, `about`, `ws` or `wss`.
- `http://localhost/PATH` is **refused** unless the client is registered with `--allow-localhost` (a name can be re-pointed; some
  tools need it; the registration says so).

`redirect_uri` is required on every request. A repeated parameter, and `request` / `request_uri`, are an error page.

## The browser flow (authorization code with PKCE)

1. The app opens `GET {public_url}/oauth/authorize?response_type=code&client_id=...&redirect_uri=...&code_challenge=...&code_challenge_method=S256&state=...&scope=...&resource=...`.
   PKCE with `S256` is required; `plain` and a request without it are refused.
2. tfmd checks before it shows anything. An unknown or disabled client, a client without the `code` flow, or a redirect URI that does
   not match is an **error page - never a redirect**. Every later fault is a redirect to the registered address carrying `error`,
   `state` and `iss` (RFC 9207): `invalid_request` (no or bad PKCE), `unsupported_response_type`, `invalid_scope` (an unknown word),
   `invalid_target` (a resource the client may not ask for). A known scope beyond the client's ceiling is **dropped**, not refused;
   no `scope` means `read`.
3. `resource` is `{public_url}/api/v1/dbs/{db}` (the API of one database) or `{public_url}/mcp` (the agent door), compared after
   removing one trailing `/`. Left out, it means the client's one audience; the database is the one in the address or, for `mcp` or
   a client with several, the one the person picks.
4. The person signs in **on tfmd's own page** (password and, if they have one, the second factor, with the studio's lock-outs). A
   studio session already open is used through the page's "Continue" link, so the studio's cookie (which is `SameSite=Strict` and
   never changes) is sent. A session in **admin mode** is refused: leave admin mode first. When the person's own sign-in is older than
   an hour (`oauth_recent_signin_seconds`) and the app would get more than `read`, the password is asked again.
5. **Consent, every time.** The page says who is signed in (with "use another account"), the app's name and where it sends the person
   back (or "a program on this computer"), what it is for (the API, or an AI agent through MCP), the database, and one checkbox per
   scope the person's role can use - `read` ticked, the others not. The person can only narrow. If a gate would stop the token
   (the person's `api` flag, the database's `api_enabled`, for an agent also `ai` and `ai_enabled`) the page names it and shows **no
   Allow**. The form carries the session's CSRF value and a hash of the exact request; the answer must come with an `Origin` that is
   `public_url` and the same session and person, and the whole request is checked again - so another tab, another person or a
   changed request is refused (`403`, no code).
6. On Allow, a `303` to the redirect URI with `code`, `state` and `iss`. The code (`tfmdo_...`) lives **60 seconds** and is used
   **once**.
7. The app posts `grant_type=authorization_code`, `code`, `redirect_uri`, `client_id` and `code_verifier` to `POST /oauth/token`
   (a secret client authenticates). The gates are checked again. A wrong verifier **uses the code up** once the client has
   authenticated, so a guess is never retried; a **second use of a code revokes the authorization it made**.

The answer is `{"access_token", "token_type": "Bearer", "expires_in", "refresh_token", "scope", "db"}`: `scope` is what was
granted (often less than asked) and `db` the database, which the person may have picked.

## The device flow (a device with no browser)

1. The device posts `client_id` (and `scope`, `resource`) to `POST /oauth/device_authorization` and gets `device_code`
   (`tfmdv_...`), `user_code` (eight consonants, shown `WDJB-MJHT`), `verification_uri` (`{public_url}/device`),
   `verification_uri_complete`, `expires_in` 600 and `interval` 5. Ten requests a minute per address and 1,000 waiting codes per
   client; beyond them `429` / `slow_down`.
2. The person opens `/device`, signs in, and **types the code** (case and dash do not matter). `verification_uri_complete` only
   **fills the code in**: the person always confirms. The page says: *A device is asking to sign in as you. It asked at TIME from
   ADDRESS. Only continue if you started this yourself on a device in front of you.* A code is used once: allowed or denied, it is dead.
   Five wrong codes within 15 minutes lock that person's `/device` page for 15 minutes (`429`); the count is stored, a restart forgets
   nothing.
3. A device is offered only the client's device ceiling (`read` as delivered, never `deploy`), and its authorization lasts **7 days at
   most**.
4. The device polls `POST /oauth/token` with `grant_type=urn:ietf:params:oauth:grant-type:device_code`: `authorization_pending`,
   `slow_down` (the interval grows by 5 seconds), `access_denied`, `expired_token`; after success the code answers `invalid_grant`.

## What an access token is, and what it may do

An access token (`tfmda_...`) is tfmd's ordinary opaque token with an **audience** added; there is no JWT.

- **Audience.** `api` works on `/api/v1/dbs/{database}/...` for **its one database** and under `/api/v1/system/...` only on `whoami`;
  `mcp` works on `/mcp` for its database (and answers `GET /api/v1/whoami` too, with `audience: "mcp"` and its `db` - that is how an app learns which database was picked). An `mcp` token on the API, an `api` token on `/mcp`, or either on another database is
  `401 auth.token_invalid`, naming the audience and database, with `WWW-Authenticate: Bearer resource_metadata="..."`. So an agent's
  token can never skip the person's approval of its writes by calling the API itself. The audience, database and scopes never change
  across refreshes. (A person's own tokens, made in the studio, have no audience - that is the person's own act.)
- **Gates, at every request.** The person's `api` flag, the database's `api_enabled`, for `mcp` also `ai` and `ai_enabled`,
  `oauth_enabled`, the client enabled, and the person not locked by an administrator - each closed one is `403 permission.denied`,
  `reason: "gate"`, `gate` naming it (`api`, `api_enabled`, `ai`, `ai_enabled`, `oauth_enabled`, `client`, `person_locked`), never a
  `401`, so a client does not loop through sign-in. A scope the token lacks is `403`, `reason: "scope"`, with
  `WWW-Authenticate: Bearer error="insufficient_scope", scope="..."`; a `401` carries `scope="read"`.
- **Rights.** The token's scopes are intersected at every request with the person's **current** role and grants (narrowing the person
  narrows the token at once) and with the client's current ceiling; `deploy` only for a developer; never admin.
- **One live access token per authorization**: a refresh ends the previous one (after the grace below), so an app counts once
  against the 100-tokens limit however often it refreshes. `whoami` for an app's token adds `audience`, `client_id` and
  `authorization`. Apps' tokens are not in `GET /system/tokens`; the person's apps are in `GET /system/session/authorizations`.

Unattended scripts belong with **service users** and their tokens, not refresh tokens.

### Refresh tokens

A refresh token (`tfmdr_...`) is used once and **rotated**. Idle for `oauth_refresh_idle_seconds` (7 days) or past
`oauth_authorization_max_seconds` (30 days from consent; 7 for a device) and the person agrees again. A refresh may ask for the same
`resource` and a **narrower** `scope`; a wider one is `invalid_scope`, another resource `invalid_target`.

For **30 seconds** after a rotation the server keeps, **in memory only**, the pair it made: the previous refresh token presented again
by the same client (a lost reply, two terminals) gets the very same answer, and the previous access token keeps working. After a
restart the pair is gone: the previous token is `invalid_grant` and **nothing is revoked** (the app signs in again). Any older
refresh token, or the previous one after its 30 seconds, is a copied token: the **whole authorization is revoked**, audited, and the
person's `GET /system/session` carries a notice (`notices`) and the studio says: *An app's sign-in was revoked because an old refresh
token was used - it may have been copied. Sign the app in again.* A refresh with a gate closed is refused (`access_denied`) and
gives nothing.

### Ending a sign-in

| Event | Effect |
|---|---|
| `tfmd oauth off` | **stops** every app's token (`403`); `on` brings them back |
| client disabled | **stops** its tokens (`403`, `gate: "client"`); enabled brings them back |
| client removed | **revokes** and deletes its authorizations |
| the automatic sign-in lock-out (wrong passwords) | **nothing**: anyone who knows a name could cause it, so it never touches a person's apps |
| an administrator locks the person | **stops** their tokens (`403`, `person_locked`); unlocking brings them back |
| the person's password set again, a second factor reset, the person removed | **revokes** every authorization of the person |
| the person's role in a database removed | **revokes** the authorizations for that database |
| `POST /oauth/revoke` with a refresh token | revokes the whole authorization; with an access token ends that token only; **always `200`** (RFC 7009), also for an unknown value |
| the person ends an app (studio: Tokens page, "Apps signed in as you") | revokes it (`revoked_why: person`) |
| an administrator ends one, or all of a client's or a person's | revokes (`revoked_why: admin`) |

`revoked_why` is one of `reuse`, `password_reset`, `factor_reset`, `person_removed`, `role_lost`, `admin`, `person`,
`client_removed`.

## Where everything is

| What | Where |
|---|---|
| issuer | `public_url` |
| authorization server metadata (RFC 8414) | `GET /.well-known/oauth-authorization-server` |
| protected resource metadata (RFC 9728), path-inserted | `GET /.well-known/oauth-protected-resource/mcp` and `.../api/v1/dbs/{db}` (the same document for a database that does not exist, so names cannot be probed) |
| authorization, token, revocation, device | `/oauth/authorize`, `/oauth/token`, `/oauth/revoke`, `/oauth/device_authorization`, and the page `/device` |
| administration | `tfmd oauth ...`, `/api/v1/system/oauth/clients`, `/api/v1/system/oauth/authorizations` (admin mode) |
| the person's own | `GET /api/v1/system/session/authorizations`, `DELETE .../{id}` (a signed-in session, never a token) |

The metadata, the pages and the endpoints answer `404` while signing in for apps is off. Every OAuth answer and page is
`Cache-Control: no-store`, `Referrer-Policy: no-referrer` and carries `X-Request-Id`; every page also `frame-ancestors 'none'` and
`X-Frame-Options: DENY`. `/oauth/token` is rate limited per client and per address (`429` with `Retry-After`).

### OAuth errors

The endpoints outside `/api/v1` answer with **RFC 6749's JSON** - `error`, `error_description`, `error_uri` (into
`{public_url}/api/v1/problems`) - not problem+json. A wrong client secret is `401` with `WWW-Authenticate: Basic`. The codes are in
`GET /api/v1/problems` with `kind: "oauth"`:

| Status | `error` | When |
|---|---|---|
| 400 | `invalid_request` | a parameter missing, repeated or malformed; PKCE missing, `plain` or malformed; a secret in the query string |
| 401 | `invalid_client` | the client is unknown, disabled or did not authenticate |
| 400 | `invalid_grant` | a code, refresh token or device code that was used, expired, revoked, or belongs to another client or redirect; a wrong verifier |
| 400 | `unauthorized_client` | the client may not use that flow |
| 400 | `unsupported_grant_type` | not `authorization_code`, `refresh_token` or the device code grant |
| 400 | `unsupported_response_type` | not `code` |
| 400 | `invalid_scope` | an unknown scope word, or a refresh asking for more than was agreed |
| 400 | `invalid_target` | a `resource` the client may not ask for, or one that differs from the agreed |
| 400 | `access_denied` | the person said no, or a gate is closed |
| 400 | `authorization_pending`, `slow_down`, `expired_token` | the device flow's polling answers |

## CORS: none as delivered

A browser app on another origin cannot call tfmd as delivered (no CORS headers at all). An administrator in admin mode may set
`cors_origins`, a JSON list of **exact** origins (`["https://shop.example.com"]`; no wildcard, no `null`). Then those origins
only are answered - on `/api/v1/dbs/...`, `/mcp`, `/oauth/token`, `/oauth/revoke` and the metadata documents, not
`/oauth/device_authorization` - with `Access-Control-Allow-Origin` of that origin, `Vary: Origin` on every answer of those routes,
the headers `Authorization, Content-Type, If-Match, If-None-Match, Idempotency-Key, MCP-Protocol-Version, Mcp-Session-Id` (and the
MCP headers `MCP-Method` and `Mcp-Name`), the exposed headers `ETag, Link, Location, Retry-After, RateLimit, RateLimit-Policy,
X-Request-Id, WWW-Authenticate`, and `Access-Control-Max-Age: 600`. **Never** `Access-Control-Allow-Credentials`, and a cross-origin
request that carries the session cookie is refused. This is a documented loosening; the settings page says so while it is set.

## Settings

`public_url`, `oauth_enabled`, `oauth_access_seconds` (300-86,400; 3,600), `oauth_refresh_idle_seconds` (7 days),
`oauth_authorization_max_seconds` (30 days; at most 90), `oauth_recent_signin_seconds` (3,600), `oauth_device_code_seconds` (600),
`oauth_device_pending_max` (1,000), `cors_origins` ([api.md](api.md) has the table). The four of those that are about how long
something waits - `oauth_refresh_idle_seconds`, `oauth_recent_signin_seconds`, `oauth_device_code_seconds`,
`oauth_device_pending_max` - can only be **lowered** below their delivered value (a lower number is tighter; the tests use that).

## Health and audit

Every client added, changed, disabled, enabled, re-keyed or removed; signing in on the app page; consent given, narrowed or refused;
a code issued and redeemed; a code used twice; a refresh; a reuse; an authorization revoked and why; a device code asked for,
entered wrongly, allowed, refused, redeemed - each is an audit entry naming the person, the client and the request id, and **never a
code, a token or a secret**. The studio's *Apps* page (administrators, admin mode) lists the clients, the authorizations, and a short
health list: clients not used for 90 days and public clients that may start a device sign-in. A person's own apps are on the
*Tokens* page.

## Not offered

Dynamic client registration, client metadata documents, JWT access tokens, token introspection, OpenID Connect (`openid` is an unknown
scope), DPoP, PAR, the implicit grant, the password grant and client credentials (a machine uses a service user), PKCE `plain`.
