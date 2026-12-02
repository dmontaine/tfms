# WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

"""The WebMV API client: standard library only (``http.client``, ``ssl``, ``json``).

``Client`` talks to a WebMV server over HTTP(S) or over a Unix socket (local use), with a bearer
token.  The client never stores a password (a person signs in through the studio and makes a
token there), never turns TLS verification off (``cafile`` adds a private CA; nothing removes
the check), and never builds a query by joining strings (values go in ``params``).
"""

from __future__ import annotations

import http.client
import ipaddress
import json
import math
import re
import secrets
import socket
import ssl
import time
import urllib.parse
from dataclasses import dataclass, field as _dc_field
from decimal import Decimal
from typing import Any, Iterable, Iterator, Mapping, Sequence

from .errors import ConnectionFailed, WebMVError, error_from_response


class ExportIncomplete(WebMVError):
    """A streamed export ended without its closing line: the stream was cut short, what was read is not the whole answer."""

from .records import Fields, Record, RecordPage, Written, check_fields

__all__ = [
    "Client",
    "Database",
    "FileInfo",
    "Put",
    "Delete",
    "TxResult",
    "Patch",
    "BatchResult",
    "Whoami",
    "Change",
    "ChangePage",
    "Operation",
    "ExportIncomplete",
    "QueryResult",
    "CallResult",
    "Deployed",
    "Event",
    "API_BASE",
]

API_BASE = "/api/v1"


# ---------------------------------------------------------------------------------------------
# Small result types
# ---------------------------------------------------------------------------------------------


@dataclass(frozen=True)
class Database:
    name: str
    role: str | None
    users_read_raw: bool = False


@dataclass(frozen=True)
class FileInfo:
    name: str
    sensitive: bool
    encrypted: tuple[str, ...]  # field NAMES
    rights: tuple[str, ...]  # read, create, update, delete, run


@dataclass(frozen=True)
class Put:
    """A write inside a transaction.  Exactly one of ``if_match`` (replace) or ``create_only``."""

    file: str
    id: str
    fields: Fields
    if_match: str | None = None
    create_only: bool = False


@dataclass(frozen=True)
class Delete:
    """A delete inside a transaction; ``if_match`` is required by the server."""

    file: str
    id: str
    if_match: str | None = None


@dataclass(frozen=True)
class TxResult:
    op: str
    file: str
    id: str
    etag: str | None


@dataclass(frozen=True)
class Patch:
    """A partial write inside a batch: the fields sent change, the others stay.  ``if_match`` is optional."""

    file: str
    id: str
    fields: Fields
    if_match: str | None = None


@dataclass(frozen=True)
class BatchResult:
    """What one item of a batch did.  ``ok`` is False only in a batch that was not atomic and for an item that failed:
    then ``problem`` is its problem document and ``status`` its status.  ``body`` is the record (None for a delete)."""

    index: int
    ok: bool
    status: int
    body: Record | None = None
    problem: dict[str, Any] | None = None

    @property
    def etag(self) -> str | None:
        return self.body.etag if self.body is not None else None


@dataclass(frozen=True)
class Whoami:
    """Who the credential is (``GET /whoami``)."""

    user: str
    kind: str  # "token" or "session"
    db: str | None
    role: str | None
    scopes: tuple[str, ...]
    rights: tuple[str, ...]
    expires_at: str | None
    gates: dict[str, bool]
    quotas: dict[str, int]


@dataclass(frozen=True)
class Change:
    """One record change of the change feed."""

    seq: int
    file: str
    id: str
    action: str  # "write" or "delete"
    etag: str | None
    at: str


@dataclass
class ChangePage:
    """A page of the change feed; ``next`` is the opaque cursor of the page after it (None at the end: poll again with the last
    ``seq`` read as ``since``)."""

    changes: list[Change]
    next: str | None


@dataclass
class Operation:
    """A long piece of work started with ``Prefer: respond-async``: ``state`` is queued, running, succeeded, failed or
    cancelled; ``result`` (a success) or ``problem`` (a failure) is set when it finished."""

    id: str
    kind: str
    state: str
    done: int
    total: int
    created_at: str
    started_at: str | None = None
    finished_at: str | None = None
    result: Any = None
    problem: dict[str, Any] | None = None

    @property
    def finished(self) -> bool:
        return self.state in ("succeeded", "failed", "cancelled")

    @classmethod
    def from_json(cls, d: Mapping[str, Any]) -> "Operation":
        p = d.get("progress") or {}
        return cls(
            id=d["id"],
            kind=d["kind"],
            state=d["state"],
            done=int(p.get("done", 0)),
            total=int(p.get("total", 0)),
            created_at=d["created_at"],
            started_at=d.get("started_at"),
            finished_at=d.get("finished_at"),
            result=d.get("result"),
            problem=d.get("problem"),
        )


@dataclass
class QueryResult:
    """A query answer (JSON format).

    ``rows`` is one list per row, one cell per column; a cell holding several values is a list
    and an empty cell is None.  A decimal cell is a text at the column's scale (``"100.00"``):
    use ``Decimal(cell)`` when you calculate.  ``row_count`` is the size of the whole answer,
    ``len(rows)`` the size of this page.  When the answer is held on the server (sorted,
    grouped or large) ``result_id`` is set, ``expires_at`` says until when, and ``next`` is the
    cursor of the next page: :meth:`Client.query_pages` or :meth:`Client.query_page` fetch the rest.
    """

    columns: list[dict[str, Any]]
    rows: list[list[Any]]
    row_count: int
    offset: int = 0
    result_id: str | None = None
    next: str | None = None
    expires_at: str | None = None
    warnings: list[Any] = _dc_field(default_factory=list)
    raw: dict[str, Any] = _dc_field(default_factory=dict)

    @property
    def column_names(self) -> list[str]:
        return [c["name"] for c in self.columns]

    def dicts(self) -> list[dict[str, Any]]:
        """Each row as ``{column name: cell}``."""
        names = self.column_names
        return [dict(zip(names, r)) for r in self.rows]

    @property
    def more(self) -> bool:
        """True when rows remain on the server after this page (``next`` is the cursor)."""
        return self.result_id is not None and self.next is not None

    @classmethod
    def from_json(cls, d: Mapping[str, Any]) -> "QueryResult":
        return cls(
            columns=list(d.get("columns", [])),
            rows=list(d.get("rows", [])),
            row_count=int(d.get("row_count", len(d.get("rows", [])))),
            offset=int(d.get("offset", 0) or 0),
            result_id=d.get("result_id"),
            next=d.get("next"),
            expires_at=d.get("expires_at"),
            warnings=list(d.get("warnings", []) or []),
            raw=dict(d),
        )


@dataclass(frozen=True)
class CallResult:
    """The answer of an API subroutine: its OUT / INOUT parameters and what it printed."""

    out: dict[str, Any]
    output: str


@dataclass
class Deployed:
    """A stored candidate.  It is not live: promoting it is an administrator's act, not a token's."""

    version: int
    state: str
    live: int | None  # the live version's number, or None when nothing is live
    digest: str
    programs: list[dict[str, Any]]
    files: list[str]
    forms: list[str]
    warnings: list[str]
    diagnostics: list[dict[str, Any]]
    raw: dict[str, Any] = _dc_field(default_factory=dict)


@dataclass(frozen=True)
class Event:
    """One server-sent event.  ``id`` is what to pass as ``last_event_id`` to resume after it.
    A record event's ``data`` is ``{seq, file, id, action, etag, at}``."""

    id: str | None
    event: str
    data: Any
    retry: int | None = None


# ---------------------------------------------------------------------------------------------
# Transport
# ---------------------------------------------------------------------------------------------


class _UnixHTTPConnection(http.client.HTTPConnection):
    """``http.client`` over an AF_UNIX stream socket."""

    def __init__(self, path: str, timeout: float | None) -> None:
        super().__init__("localhost", timeout=timeout)
        self._unix_path = path

    def connect(self) -> None:
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.settimeout(self.timeout)  # a float, or None to block
        try:
            s.connect(self._unix_path)
        except OSError:
            s.close()
            raise
        self.sock = s


def dumps(obj: Any, *, indent: int | None = None) -> str:
    """JSON text of ``obj`` in which a ``Decimal`` is written as the JSON number with exactly its
    digits (``Decimal("2.50")`` -> ``2.50``).  ``json`` itself cannot do this, and ``float`` would
    round money.  The Decimals are marked with a per-call random nonce a caller cannot guess, so no
    text a person supplies can ever be mistaken for a number."""
    nonce = secrets.token_hex(12)
    head = f"\x00{nonce}:"

    def mark(o: Any) -> Any:
        if isinstance(o, Decimal):
            if not o.is_finite():
                raise ValueError(f"{o} is not a JSON number")
            return f"{head}{o:f}\x00"
        if isinstance(o, Mapping):
            return {k: mark(v) for k, v in o.items()}
        if isinstance(o, (list, tuple)):
            return [mark(v) for v in o]
        return o

    text = json.dumps(mark(obj), ensure_ascii=False, allow_nan=False, indent=indent)
    return re.sub(r'"\\u0000' + nonce + r':(-?[0-9]+(?:\.[0-9]+)?)\\u0000"', r"\1", text)


def _is_loopback(host: str) -> bool:
    if host == "localhost" or host.endswith(".localhost"):
        return True
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return False


def _rate_limit(policy: str, left: str) -> dict[str, int]:
    """``"default";q=6000;w=60`` and ``"default";r=5999;t=41`` as numbers."""

    def num(text: str, key: str) -> int:
        m = re.search(r";\s*" + key + r"=(\d+)", text)
        return int(m.group(1)) if m else 0

    return {"quota": num(policy, "q"), "window": num(policy, "w"), "remaining": num(left, "r"), "reset": num(left, "t")}


def _quote(segment: str) -> str:
    if not isinstance(segment, str) or segment == "":
        raise ValueError("a name or id must be a non-empty str")
    return urllib.parse.quote(segment, safe="")


def _etag(value: str) -> str:
    """The ETag as the server writes it: quoted.  An unquoted value is quoted for you."""
    if value.startswith('"') or value.startswith('W/"'):
        return value
    return f'"{value}"'


_PARAM_SCALARS = (str, int, float, bool, Decimal)


def _check_params(params: Mapping[str, Any] | None) -> dict[str, Any] | None:
    """Parameter values are *values*: str, int, float, Decimal, bool or a list of them (for IN).

    Anything else (None, dict, bytes, a date object ...) is refused, so you convert on purpose.
    A Decimal is sent as the JSON number with exactly its digits."""
    if params is None:
        return None
    out: dict[str, Any] = {}
    for name, v in params.items():
        if not isinstance(name, str) or not name or not (name[0].isalpha() or name[0] == "_"):
            raise ValueError(f"bad parameter name {name!r}: write it without the colon, e.g. 'min' for :min")
        if not all(ch.isalnum() or ch in "._-" for ch in name):
            raise ValueError(f"bad parameter name {name!r}")
        out[name] = _param_value(name, v, top=True)
    return out


def _param_value(name: str, v: Any, top: bool) -> Any:
    if isinstance(v, (list, tuple)) and top:
        return [_param_value(name, x, top=False) for x in v]
    if isinstance(v, bool) or isinstance(v, (str, int)):
        return v
    if isinstance(v, float):
        if not math.isfinite(v):
            raise ValueError(f"parameter {name!r}: {v} is not a number")
        return v
    if isinstance(v, Decimal):
        if not v.is_finite():
            raise ValueError(f"parameter {name!r}: {v} is not a number")
        return v
    raise TypeError(f"parameter {name!r}: a value must be str, int, float, Decimal, bool or a list of them, not {type(v).__name__}")


# ---------------------------------------------------------------------------------------------
# The client
# ---------------------------------------------------------------------------------------------


class Client:
    """A WebMV API client.

    Args:
        target: ``"https://webmv.example.com"`` (or ``http://127.0.0.1:8080``), or the path of the
            server's Unix socket (``"/run/wmv/wmv.sock"``, optionally ``"unix:/run/..."``).  A
            base path other than ``/api/v1`` is allowed (a proxy prefix); ``/api/v1`` is added.
        token: an API token (``wmv_...``; a token issued earlier with the prefix ``tfmd_`` still works).  Needed for everything except :meth:`health` and
            :meth:`openapi`.  It is sent only as a bearer header, never put in a URL, never printed
            by ``repr``, and refused on a plain ``http://`` address that is not this machine.
        cafile: a PEM file with the certificate authority that signed the server's certificate
            (a private CA).  Verification of the certificate and the host name is always on;
            there is no option to turn it off.
        timeout: seconds for connecting and for each read (default 30).
    """

    def __init__(
        self,
        target: str,
        token: str | None = None,
        *,
        cafile: str | None = None,
        timeout: float | None = 30.0,
    ) -> None:
        if not isinstance(target, str) or not target:
            raise ValueError("target must be a URL or the path of a Unix socket")
        if token is not None:
            if not isinstance(token, str) or not token or any(c.isspace() or ord(c) < 33 or ord(c) > 126 for c in token):
                raise ValueError("the token must be the token text exactly as shown once at creation")
        self._token = token
        self._timeout = timeout
        self._socket: str | None = None
        self._ssl: ssl.SSLContext | None = None
        self._host = ""
        self._port: int | None = None
        self._base = API_BASE
        self._secure = False
        #: The ``X-Request-Id`` of the last answer (an error carries its own as ``request_id``).
        self.last_request_id: str | None = None
        #: What the last signed-in answer said of the rate limit: ``{"quota", "window", "remaining", "reset"}`` (or None).
        self.last_rate_limit: dict[str, int] | None = None

        if target.startswith(("http://", "https://")):
            parts = urllib.parse.urlsplit(target)
            if not parts.hostname:
                raise ValueError(f"no host in {target!r}")
            if parts.username or parts.password:
                raise ValueError("put no credentials in the URL: pass the token")
            if parts.query or parts.fragment:
                raise ValueError("the URL must be a server address, not a request")
            self._secure = parts.scheme == "https"
            self._host = parts.hostname
            self._port = parts.port
            base = parts.path.rstrip("/")
            self._base = base if base.endswith(API_BASE) else base + API_BASE
            if self._secure:
                # create_default_context: certificate and host name are verified.  No downgrade path.
                self._ssl = ssl.create_default_context(cafile=cafile)
            else:
                if cafile is not None:
                    raise ValueError("cafile is for https:// addresses")
                if token is not None and not _is_loopback(self._host):
                    raise ValueError(
                        "refusing to send a token over plain http:// to another machine; use https://"
                    )
        else:
            if cafile is not None:
                raise ValueError("cafile is for https:// addresses")
            path = target[5:] if target.startswith("unix:") else target
            if not (path.startswith("/") or path.startswith(".")):
                raise ValueError(f"{target!r} is neither an http(s) URL nor a socket path")
            self._socket = path

    def __repr__(self) -> str:  # never the token
        where = self._socket or f"{'https' if self._secure else 'http'}://{self._host}{':' + str(self._port) if self._port else ''}"
        return f"Client({where!r}, token={'<set>' if self._token else None})"

    # ---- low level --------------------------------------------------------------------------

    def _connect(self, timeout: float | None) -> http.client.HTTPConnection:
        if self._socket is not None:
            return _UnixHTTPConnection(self._socket, timeout)
        if self._secure:
            return http.client.HTTPSConnection(self._host, self._port, timeout=timeout, context=self._ssl)
        return http.client.HTTPConnection(self._host, self._port, timeout=timeout)

    def _url(self, path: str, query: Mapping[str, Any] | None) -> str:
        # A path that starts with "!" is outside /api/v1 (only /health): the proxy prefix, then the path.
        if path.startswith("!"):
            url = self._base[: -len(API_BASE)] + path[1:]
        else:
            url = self._base + path
        if query:
            q = {k: str(v) for k, v in query.items() if v is not None}
            if q:
                url += "?" + urllib.parse.urlencode(q)
        return url

    def _headers(self, extra: Mapping[str, str] | None, *, auth: bool, accept: str) -> dict[str, str]:
        h = {"Accept": accept, "User-Agent": "webmv-python/0.1"}
        if auth and self._token:
            h["Authorization"] = "Bearer " + self._token
        if extra:
            h.update(extra)
        return h

    def _send(
        self,
        method: str,
        path: str,
        *,
        query: Mapping[str, Any] | None = None,
        json_body: Any = None,
        headers: Mapping[str, str] | None = None,
        auth: bool = True,
        accept: str = "application/json",
        timeout: float | None = ...,  # type: ignore[assignment]
    ) -> tuple[http.client.HTTPConnection, http.client.HTTPResponse]:
        conn = self._connect(self._timeout if timeout is ... else timeout)
        hdrs = self._headers(headers, auth=auth, accept=accept)
        body: bytes | None = None
        if json_body is not None:
            body = dumps(json_body).encode("utf-8")
            hdrs["Content-Type"] = "application/json"
        try:
            conn.request(method, self._url(path, query), body=body, headers=hdrs)
            resp = conn.getresponse()
        except ssl.SSLError as e:
            conn.close()
            raise ConnectionFailed(f"TLS failure: {e}") from e
        except (OSError, http.client.HTTPException) as e:
            conn.close()
            raise ConnectionFailed(f"cannot reach WebMV:{e}") from e
        self.last_request_id = resp.getheader("X-Request-Id") or self.last_request_id
        policy, left = resp.getheader("RateLimit-Policy"), resp.getheader("RateLimit")
        if policy and left:
            self.last_rate_limit = _rate_limit(policy, left)
        return conn, resp

    def _request(
        self,
        method: str,
        path: str,
        *,
        query: Mapping[str, Any] | None = None,
        json_body: Any = None,
        headers: Mapping[str, str] | None = None,
        auth: bool = True,
        accept: str = "application/json",
    ) -> tuple[int, dict[str, str], bytes]:
        conn, resp = self._send(method, path, query=query, json_body=json_body, headers=headers, auth=auth, accept=accept)
        try:
            try:
                data = resp.read()
            except (OSError, http.client.HTTPException) as e:
                raise ConnectionFailed(f"connection broke while reading: {e}") from e
            hdrs = {k.lower(): v for k, v in resp.getheaders()}
            status = resp.status
        finally:
            conn.close()
        if status >= 300:
            raise error_from_response(status, hdrs, data)
        return status, hdrs, data

    def _json(self, method: str, path: str, **kw: Any) -> Any:
        status, hdrs, data = self._request(method, path, **kw)
        if status == 204 or not data:
            return None
        try:
            return json.loads(data.decode("utf-8"), parse_float=Decimal)
        except (ValueError, UnicodeDecodeError) as e:
            raise WebMVError(f"the server's answer was not JSON ({e})") from e

    # ---- service ----------------------------------------------------------------------------

    def health(self) -> bool:
        """True when the server answers its liveness check (no token needed)."""
        d = self._json("GET", "!/health", auth=False)
        return isinstance(d, dict) and d.get("status") == "ok"

    def ready(self) -> bool:
        """True when the server says it is ready (``GET /health/ready``: 503 while it starts; no token needed)."""
        try:
            d = self._json("GET", "!/health/ready", auth=False)
        except WebMVError:
            return False
        return isinstance(d, dict) and d.get("status") == "ready"

    def version(self) -> dict[str, Any]:
        """The build's version and the API's: ``{name, version, api}`` (no token needed)."""
        return self._json("GET", "/version", auth=False)

    def root(self) -> dict[str, Any]:
        """The doorway: ``{name, version, api, links}``, every entry point of the API (no token needed)."""
        return self._json("GET", "/", auth=False)

    def whoami(self, *, db: str | None = None) -> Whoami:
        """Who this credential is: user, kind (token or session), database, role, scopes, rights, expiry, gates and quotas.
        A session may name ``db`` for the role and gates of that database."""
        d = self._json("GET", "/whoami", query={"db": db})
        return Whoami(
            user=d["user"],
            kind=d["kind"],
            db=d.get("db"),
            role=d.get("role"),
            scopes=tuple(d.get("scopes", [])),
            rights=tuple(d.get("rights", [])),
            expires_at=d.get("expires_at"),
            gates=dict(d.get("gates", {})),
            quotas=dict(d.get("quotas", {})),
        )

    def openapi(self) -> dict[str, Any]:
        """The server's OpenAPI 3.1 description of itself (no token needed)."""
        return self._json("GET", "/openapi.json", auth=False)

    def problems(self) -> list[dict[str, Any]]:
        """The server's registry of problem codes: ``{code, status, message, ...}`` (no token needed)."""
        return list(self._json("GET", "/problems", auth=False)["items"])

    def session(self) -> dict[str, Any]:
        """Who this token is: ``{state, user, role, expires_at, ...}`` (the session route answers a token too)."""
        return self._json("GET", "/system/session")

    def tokens(self, *, all: bool = False) -> Iterator[dict[str, Any]]:
        """The tokens of the signed-in person (``all=True``: every token, an administrator's view),
        without their secrets: ``{id, name, user, db, role, scopes, created_at, expires_at, revoked}``."""
        return self._items("/system/tokens", {"all": "true" if all else None})

    # ---- paging -----------------------------------------------------------------------------

    def _pages(self, path: str, query: Mapping[str, Any] | None = None, *, page_size: int | None = None) -> Iterator[dict[str, Any]]:
        """Every page of a list route (``{items, next}``), following ``next`` as ``cursor``."""
        cursor: str | None = None
        while True:
            q = dict(query or {})
            q["cursor"] = cursor
            q["page_size"] = page_size
            d = self._json("GET", path, query=q)
            yield d
            cursor = d.get("next") if isinstance(d, dict) else None
            if not cursor:
                return

    def _items(self, path: str, query: Mapping[str, Any] | None = None, *, page_size: int | None = None) -> Iterator[Any]:
        for d in self._pages(path, query, page_size=page_size):
            yield from d["items"]

    # ---- databases and files ----------------------------------------------------------------

    def databases(self) -> list[Database]:
        """The databases this token may use, with the token's role in each."""
        return [Database(x["name"], x.get("role"), bool(x.get("users_read_raw", False))) for x in self._items("/dbs")]

    def files(self, db: str) -> list[FileInfo]:
        """The files of ``db`` this token may read."""
        return [_file_info(x) for x in self._items(f"/dbs/{_quote(db)}/files")]

    def create_file(self, db: str, name: str, *, sensitive: bool = False) -> FileInfo:
        """Create a file (needs the ``create`` scope and the developer role).  A new file has no
        described fields: describe them with :meth:`catalog_change` (``define_field``) before you
        write records by name.  Encrypted fields are named once they exist (a file PATCH)."""
        body: dict[str, Any] = {"name": name}
        if sensitive:
            body["sensitive"] = True
        return _file_info(self._json("POST", f"/dbs/{_quote(db)}/files", json_body=body))

    def catalog(self, db: str) -> dict[str, Any]:
        """The catalog as JSON: a JSON Schema per file, fields, relationships (what to give an AI
        assistant to explain the data)."""
        return self._json("GET", f"/dbs/{_quote(db)}/catalog")

    def catalog_change(self, db: str, change: Mapping[str, Any]) -> dict[str, Any]:
        """One catalog change as one audited transaction, for example
        ``{"op": "define_field", "file": "ORDERS", "name": "STATUS", "type": "text"}``
        (a developer; some operations also need admin mode)."""
        return self._json("POST", f"/dbs/{_quote(db)}/catalog/changes", json_body=dict(change))

    # ---- records ----------------------------------------------------------------------------

    def _rec_path(self, db: str, file: str, id: str | None = None) -> str:
        p = f"/dbs/{_quote(db)}/files/{_quote(file)}/records"
        return p if id is None else f"{p}/{_quote(id)}"

    def get_record(self, db: str, file: str, id: str, *, raw: bool = False, fields: Sequence[str] | None = None) -> Record:
        """Read one record.  The returned :class:`Record` carries its ``etag``.  ``raw=True`` asks
        for the positional view (only a developer, and the only view of an undescribed file).
        ``fields`` names the fields wanted: a partial record, with the whole record's ETag."""
        _, hdrs, data = self._request(
            "GET", self._rec_path(db, file, id), query={"view": "raw" if raw else None, "fields": ",".join(fields) if fields else None}
        )
        d = json.loads(data.decode("utf-8"))
        return Record.from_json(d, etag=hdrs.get("etag"))

    def get_records(self, db: str, file: str, ids: Sequence[str], *, fields: Sequence[str] | None = None) -> tuple[list[Record], list[str]]:
        """Several records by id in one request (at most 1,000): ``(records found, ids that are no record)``."""
        body: dict[str, Any] = {"ids": list(ids)}
        if fields:
            body["fields"] = list(fields)
        d = self._json("POST", self._rec_path(db, file) + "/get", json_body=body)
        return [Record.from_json(r) for r in d["items"]], list(d["missing"])

    def file_description(self, db: str, file: str) -> dict[str, Any]:
        """One file's description: ``{name, fields: [{name, type}], sensitive, encrypted}``."""
        return self._json("GET", f"/dbs/{_quote(db)}/files/{_quote(file)}")

    def list_records(
        self,
        db: str,
        file: str,
        *,
        cursor: str | None = None,
        page_size: int | None = None,
        prefix: str | None = None,
        raw: bool = False,
        where: str | None = None,
        fields: Sequence[str] | None = None,
    ) -> RecordPage:
        """One page of records in id order.  Pass ``page.next`` as ``cursor`` for the next page.
        Each page is a fresh snapshot (keyset paging: stable while others write).  ``where`` is a
        condition in the query language's words (``STATUS = "open"``); ``fields`` cuts each record."""
        d = self._json(
            "GET",
            self._rec_path(db, file),
            query={
                "cursor": cursor,
                "page_size": page_size,
                "prefix": prefix,
                "view": "raw" if raw else None,
                "where": where,
                "fields": ",".join(fields) if fields else None,
            },
        )
        return RecordPage([Record.from_json(r) for r in d["items"]], d.get("next"))

    def iter_records(
        self,
        db: str,
        file: str,
        *,
        prefix: str | None = None,
        page_size: int = 100,
        raw: bool = False,
        where: str | None = None,
        fields: Sequence[str] | None = None,
    ) -> Iterator[Record]:
        """Every record of ``file`` (or those whose id starts with ``prefix``), page by page."""
        cursor: str | None = None
        while True:
            page = self.list_records(db, file, cursor=cursor, page_size=page_size, prefix=prefix, raw=raw, where=where, fields=fields)
            yield from page.records
            if page.next is None or not page.records:
                return
            cursor = page.next

    @staticmethod
    def _written(status: int, hdrs: Mapping[str, str], data: bytes) -> Written:
        d = json.loads(data.decode("utf-8"))
        rec = Record.from_json(d, etag=hdrs.get("etag"))
        return Written(rec.id, rec.etag or "", status == 201, rec)

    def put_record(
        self,
        db: str,
        file: str,
        id: str,
        fields: Fields | Record,
        *,
        if_match: str | None = None,
        create_only: bool = False,
        idempotency_key: str | None = None,
    ) -> Written:
        """Write a whole record (PUT): the fields not sent become empty.

        * ``create_only=True`` sends ``If-None-Match: *``: it creates and nothing else; an
          existing record raises :class:`~webmv.errors.RecordExists` (409 ``record.duplicate``).
        * ``if_match=etag`` replaces the record you read; if it changed meanwhile the server
          answers ``412`` and :class:`~webmv.errors.Conflict` carries the current record and
          its ETag so you can merge.
        * ``fields`` may be a :class:`~webmv.records.Record`; with neither argument, its own
          ``etag`` (the one it was read with) is the ``If-Match``.

        Naming neither is sent as it is and the server refuses it (``PreconditionRequired``):
        the client never makes an unconditional overwrite for you.
        """
        if if_match is not None and create_only:
            raise ValueError("if_match and create_only exclude each other")
        if isinstance(fields, Record):
            if if_match is None and not create_only and fields.etag is not None:
                if_match = fields.etag
            fields = fields.fields
        hdrs: dict[str, str] = {}
        if create_only:
            hdrs["If-None-Match"] = "*"
        elif if_match is not None:
            hdrs["If-Match"] = _etag(if_match)
        if idempotency_key is not None:
            hdrs["Idempotency-Key"] = idempotency_key
        st, rh, data = self._request(
            "PUT", self._rec_path(db, file, id), json_body={"fields": check_fields(fields)}, headers=hdrs
        )
        return self._written(st, rh, data)

    def patch_record(self, db: str, file: str, id: str, fields: Fields, *, if_match: str) -> Written:
        """Change only the fields sent (PATCH); the others stay.  ``if_match`` (the ETag you read) is required."""
        st, rh, data = self._request(
            "PATCH",
            self._rec_path(db, file, id),
            json_body={"fields": check_fields(fields)},
            headers={"If-Match": _etag(if_match)},
        )
        return self._written(st, rh, data)

    def save_record(self, db: str, file: str, record: Record) -> Written:
        """Save a record you read back, under the ETag it was read with (optimistic concurrency)."""
        if record.etag is None:
            raise ValueError("this record has no ETag (it was not read from the server): use put_record(create_only=True)")
        w = self.put_record(db, file, record.id, record.fields, if_match=record.etag)
        record.etag = w.etag
        return w

    def create_record(self, db: str, file: str, fields: Fields, *, idempotency_key: str | None = None) -> Written:
        """Create a record with the next sequential id (the server chooses it).  With an ``idempotency_key`` a
        repeat of the request (a retry after a lost answer) answers the first answer and creates nothing more."""
        hdrs = {"Idempotency-Key": idempotency_key} if idempotency_key is not None else None
        st, rh, data = self._request("POST", self._rec_path(db, file), json_body={"fields": check_fields(fields)}, headers=hdrs)
        return self._written(st, rh, data)

    def delete_record(self, db: str, file: str, id: str, *, if_match: str) -> None:
        """Delete a record.  ``if_match`` (the ETag you read) is required."""
        self._request("DELETE", self._rec_path(db, file, id), headers={"If-Match": _etag(if_match)})

    @staticmethod
    def _batch_item(o: Put | Patch | Delete) -> dict[str, Any]:
        if isinstance(o, Put):
            if o.if_match is not None and o.create_only:
                raise ValueError("if_match and create_only exclude each other")
            w: dict[str, Any] = {"op": "put", "file": o.file, "id": o.id, "fields": check_fields(o.fields)}
            if o.create_only:
                w["if_none_match"] = "*"
            elif o.if_match is not None:
                w["if_match"] = _etag(o.if_match)
        elif isinstance(o, Patch):
            w = {"op": "patch", "file": o.file, "id": o.id, "fields": check_fields(o.fields)}
            if o.if_match is not None:
                w["if_match"] = _etag(o.if_match)
        elif isinstance(o, Delete):
            w = {"op": "delete", "file": o.file, "id": o.id}
            if o.if_match is not None:
                w["if_match"] = _etag(o.if_match)
        else:
            raise TypeError("a batch holds Put, Patch and Delete items")
        return w

    def batch(
        self,
        db: str,
        items: Sequence[Put | Patch | Delete],
        *,
        atomic: bool = True,
        idempotency_key: str | None = None,
    ) -> list[BatchResult]:
        """Apply up to 1,000 writes in one request.

        Atomic (the default): all or nothing.  A failure raises the failing item's own error
        (:class:`~webmv.errors.Conflict`,``RecordExists`` ...; ``exc.pointer`` is ``/items/N`` and, for a
        conflict, ``exc.index`` is N) and nothing is written.  With ``atomic=False`` each item is
        applied alone and the answer holds a :class:`BatchResult` for each - look at ``ok``.
        A ``Put`` with neither ``if_match`` nor ``create_only`` creates (and is refused for a record that exists).
        """
        body: dict[str, Any] = {"items": [self._batch_item(o) for o in items]}
        if not atomic:
            body["atomic"] = False
        hdrs = {"Idempotency-Key": idempotency_key} if idempotency_key is not None else None
        d = self._json("POST", f"/dbs/{_quote(db)}/batch", json_body=body, headers=hdrs)
        out: list[BatchResult] = []
        for r in d["results"]:
            rec = r.get("body")
            out.append(
                BatchResult(
                    index=int(r["index"]),
                    ok=bool(r["ok"]),
                    status=int(r["status"]),
                    body=Record.from_json(rec, etag=rec.get("etag")) if isinstance(rec, dict) else None,
                    problem=r.get("problem"),
                )
            )
        return out

    def transaction(self, db: str, ops: Sequence[Put | Delete]) -> list[TxResult]:
        """Apply writes and deletes as ONE commit: all or nothing (an atomic :meth:`batch`).

        A failed precondition raises :class:`~webmv.errors.Conflict` (``exc.index`` is the index
        of the operation that failed) and nothing is written.
        """
        done = self.batch(db, ops)
        return [
            TxResult("delete" if isinstance(o, Delete) else "put", o.file, o.id, r.etag)
            for o, r in zip(ops, done)
        ]

    # ---- locks ------------------------------------------------------------------------------

    def lock(self, db: str, file: str, id: str | None = None, *, mode: str = "update", wait_seconds: float = 0) -> int:
        """Take a record (or, with ``mode="file"``, file) lock held until :meth:`unlock` or the
        token's session ends.  Returns the lock number.  Raises ``LockTimeout`` when the wait
        (``wait_seconds``, fractions allowed) ran out."""
        if mode not in ("shared", "update", "file"):
            raise ValueError("mode is shared, update or file")
        body: dict[str, Any] = {"file": file, "mode": mode, "wait_seconds": wait_seconds}
        if id is not None:
            body["id"] = id
        return int(self._json("POST", f"/dbs/{_quote(db)}/locks", json_body=body)["lock"])

    def unlock(self, db: str, lock: int) -> None:
        """Release a lock of your own by its number."""
        self._request("DELETE", f"/dbs/{_quote(db)}/locks/{int(lock)}")

    # ---- queries ----------------------------------------------------------------------------

    def query(
        self,
        db: str,
        sentence: str | None = None,
        *,
        tree: Mapping[str, Any] | None = None,
        params: Mapping[str, Any] | None = None,
        page_size: int | None = None,
    ) -> QueryResult:
        """Run a query sentence (``LIST ORDERS AMOUNT WHERE STATUS = :s``) or a query tree.

        Write each value as ``:name`` in the sentence and pass it in ``params``.  Never join a
        value into the sentence: a value is only a value on the server, so a quote or the word
        OR inside it cannot change the query.  A sorted, grouped or large answer is held on the
        server: use :meth:`query_pages` to read it all.
        """
        d = self._query_body(sentence, tree, params, page_size, "json")
        return QueryResult.from_json(self._json("POST", f"/dbs/{_quote(db)}/query", json_body=d))

    def query_csv(
        self,
        db: str,
        sentence: str | None = None,
        *,
        tree: Mapping[str, Any] | None = None,
        params: Mapping[str, Any] | None = None,
    ) -> str:
        """The answer as CSV text (columns named by field name)."""
        d = self._query_body(sentence, tree, params, None, "csv")
        _, _, data = self._request("POST", f"/dbs/{_quote(db)}/query", json_body=d, accept="text/csv")
        return data.decode("utf-8")

    def explain(
        self,
        db: str,
        sentence: str | None = None,
        *,
        tree: Mapping[str, Any] | None = None,
        params: Mapping[str, Any] | None = None,
    ) -> dict[str, Any]:
        """The plan and the canonical tree of a query, without running it."""
        d = self._query_body(sentence, tree, params, None, None)
        return self._json("POST", f"/dbs/{_quote(db)}/query/explain", json_body=d)

    def sentence_of(self, db: str, tree: Mapping[str, Any]) -> str:
        """The canonical sentence of a query tree (nothing is run)."""
        return self._json("POST", f"/dbs/{_quote(db)}/query/sentence", json_body={"tree": dict(tree)})["sentence"]

    def query_page(
        self, db: str, result_id: str, *, cursor: str | None = None, page_size: int | None = None, limit: int | None = None
    ) -> QueryResult:
        """A page of a held answer (``QueryResult.result_id``): the first page without ``cursor``,
        the following with the previous page's ``next``.  The answer expires (``expires_at``);
        ``limit`` only caps the total rows served."""
        d = self._json(
            "GET",
            f"/dbs/{_quote(db)}/results/{_quote(result_id)}",
            query={"cursor": cursor, "page_size": page_size, "limit": limit},
        )
        r = QueryResult.from_json(d)
        r.result_id = r.result_id or result_id
        return r

    def query_pages(
        self,
        db: str,
        sentence: str | None = None,
        *,
        tree: Mapping[str, Any] | None = None,
        params: Mapping[str, Any] | None = None,
        page_size: int = 1000,
    ) -> Iterator[QueryResult]:
        """Run a query and yield its answer page by page (the first page, then the held rest)."""
        page = self.query(db, sentence, tree=tree, params=params, page_size=page_size)
        yield page
        while page.more:
            assert page.result_id is not None and page.next is not None
            page = self.query_page(db, page.result_id, cursor=page.next, page_size=page_size)
            if not page.rows:
                return
            yield page

    def drop_result(self, db: str, result_id: str) -> None:
        """Drop a held answer early."""
        self._request("DELETE", f"/dbs/{_quote(db)}/results/{_quote(result_id)}")

    @staticmethod
    def _query_body(
        sentence: str | None,
        tree: Mapping[str, Any] | None,
        params: Mapping[str, Any] | None,
        page_size: int | None,
        fmt: str | None,
    ) -> dict[str, Any]:
        if (sentence is None) == (tree is None):
            raise ValueError("give a sentence or a tree, not both and not neither")
        if sentence is not None and not isinstance(sentence, str):
            raise TypeError("the sentence is a str")
        d: dict[str, Any] = {}
        if sentence is not None:
            d["sentence"] = sentence
        else:
            d["tree"] = dict(tree)  # type: ignore[arg-type]
        p = _check_params(params)
        if p:
            d["params"] = p
        if page_size is not None:
            d["page_size"] = int(page_size)
        if fmt is not None:
            d["format"] = fmt
        return d

    # ---- saved lists ------------------------------------------------------------------------

    def save_result(self, db: str, result_id: str, name: str) -> dict[str, Any]:
        """Keeps the list of ids a ``SELECT ... TO x`` made (its held result) under ``name``: ``{name, file, count}``.

        Needs the create scope. Use the list later with ``LIST file USING name``."""
        return self._json("POST", f"/dbs/{_quote(db)}/results/{_quote(result_id)}/save", json_body={"name": name})

    # ---- API subroutines --------------------------------------------------------------------

    def call(self, db: str, name: str, args: Mapping[str, Any] | None = None, *, version: int | None = None) -> CallResult:
        """Call an API subroutine of the live deployment with arguments of its declared types.

        Needs the ``run`` scope and the ``run`` right.  ``version=N`` runs a stored candidate
        instead of the live one (a developer's preview).  The OUT / INOUT parameters come back in
        ``.out``; a ``number`` is a decimal text (``"3.5"``): ``Decimal(out["TOTAL"])``.
        """
        d = self._json(
            "POST",
            f"/dbs/{_quote(db)}/call/{_quote(name)}",
            query={"version": version},
            json_body={"args": dict(args or {})},
        )
        return CallResult(dict(d.get("out", {})), str(d.get("output", "")))

    def programs(self, db: str, *, source: bool = False, version: int | None = None) -> list[dict[str, Any]]:
        """The API subroutines of the live (or a candidate) deployment, with their typed parameters
        (each ``{name, kind, signature, digest, trusted, trust, ...}``); ``source=True`` adds each source."""
        return list(
            self._items(
                f"/dbs/{_quote(db)}/programs", {"source": "true" if source else None, "version": version}
            )
        )

    def program(self, db: str, name: str, *, version: int | None = None) -> dict[str, Any]:
        """One program with its ``source``, ``signature``, ``digest`` and whether it is ``trusted``."""
        return self._json("GET", f"/dbs/{_quote(db)}/programs/{_quote(name)}", query={"version": version})

    def trust(self, db: str) -> list[dict[str, Any]]:
        """The trusts of ``db``: which program digests an administrator allowed definer rights or
        os access (each ``{name, digest, definer, os, os_change, trusted_by, trusted_at, current}``).
        Trust is an administrator's, in admin mode: a token is refused (``PermissionDenied``)."""
        return list(self._items(f"/dbs/{_quote(db)}/trust"))

    # ---- deployments ------------------------------------------------------------------------

    def check_project(
        self, db: str, programs: Mapping[str, str] | None = None, files: Mapping[str, str] | None = None
    ) -> dict[str, Any]:
        """Check a bundle exactly as a deploy would and store nothing: ``{ok, errors, warnings, diagnostics}``."""
        return self._json(
            "POST",
            f"/dbs/{_quote(db)}/check",
            json_body={"kind": "project", "programs": dict(programs or {}), "files": dict(files or {})},
        )

    def check_file(self, db: str, path: str, text: str) -> dict[str, Any]:
        """Check one project file (``programs/x.bas``, ``forms/x.form.json`` ...)."""
        return self._json(
            "POST", f"/dbs/{_quote(db)}/check", json_body={"kind": "project", "file": path, "text": text}
        )

    def deploy(self, db: str, programs: Mapping[str, str], files: Mapping[str, str] | None = None) -> Deployed:
        """Store a bundle as the next version, a CANDIDATE.  Nothing changes for anyone else.

        Needs the ``deploy`` scope.  If anything fails nothing is stored and
        :class:`~webmv.errors.DeployRejected` lists every diagnostic.  This client has no promote:
        making a version live is an administrator's act (or a developer's session, where the
        database allows it), never an API token's.
        """
        d = self._json(
            "POST",
            f"/dbs/{_quote(db)}/deployments",
            json_body={"programs": dict(programs), "files": dict(files or {})},
        )
        return Deployed(
            version=int(d["version"]),
            state=str(d["state"]),
            live=d.get("live"),
            digest=str(d.get("digest", "")),
            programs=list(d.get("programs", [])),
            files=list(d.get("files", [])),
            forms=list(d.get("forms", [])),
            warnings=list(d.get("warnings", [])),
            diagnostics=list(d.get("diagnostics", [])),
            raw=dict(d),
        )

    def deployments(self, db: str) -> dict[str, Any]:
        """The kept versions, newest first: ``{live, latest, keep, items: [{version, state, created_at, ...}]}``
        (every page is read)."""
        out: dict[str, Any] = {}
        items: list[Any] = []
        for d in self._pages(f"/dbs/{_quote(db)}/deployments"):
            out = {k: v for k, v in d.items() if k not in ("items", "next")}
            items.extend(d["items"])
        out["items"] = items
        return out

    def deployment(self, db: str, version: int, *, source: bool = False) -> dict[str, Any]:
        """One version; with ``source=True`` every source and file text."""
        return self._json(
            "GET", f"/dbs/{_quote(db)}/deployments/{int(version)}", query={"source": "true" if source else None}
        )

    # ---- approvals --------------------------------------------------------------------------

    def approvals(self, db: str, *, state: str | None = None) -> list[dict[str, Any]]:
        """The approvals the *signed-in person* has been asked to decide in ``db``, newest first
        (an approval is a person deciding an agent's act).

        The server answers this route to a person's session only, so with a bearer token it raises
        :class:`~webmv.errors.PermissionDenied`: a token never sees or decides approvals, not even
        its own.  The method exists so a script can find that out plainly.
        """
        return list(self._items(f"/dbs/{_quote(db)}/approvals", {"state": state}))

    def approval(self, db: str, id: str) -> dict[str, Any]:
        """One approval (same restriction as :meth:`approvals`)."""
        return self._json("GET", f"/dbs/{_quote(db)}/approvals/{_quote(id)}")

    # ---- events -----------------------------------------------------------------------------

    def events(
        self,
        db: str,
        *,
        last_event_id: str | int | None = None,
        idle_timeout: float | None = None,
        reconnect: bool = False,
        max_reconnects: int | None = None,
        _route: str = "events",
    ) -> Iterator[Event]:
        """Follow the change events of ``db`` (Server-Sent Events): ``record`` events carry
        ``{seq, file, id, action, etag, at}`` in ``event.data``.

        Resume: ``last_event_id`` (an earlier ``Event.id``) asks for what came after it.  With
        ``reconnect=True`` a dropped connection is reopened after the server's ``retry`` delay,
        resuming from the last event seen, so no event is missed or repeated.  ``idle_timeout``
        ends the iteration when nothing arrives for that many seconds (default: wait forever).
        Close the generator (``.close()`` or leave the ``for``) to close the connection.
        """
        last = None if last_event_id is None else str(last_event_id)
        retry_ms = 3000
        reconnects = 0
        while True:
            hdrs = {"Last-Event-ID": last} if last is not None else None
            conn, resp = self._send(
                "GET",
                f"/dbs/{_quote(db)}/{_route}",
                headers=hdrs,
                accept="text/event-stream",
                timeout=idle_timeout,
            )
            try:
                if resp.status != 200:
                    hdr = {k.lower(): v for k, v in resp.getheaders()}
                    raise error_from_response(resp.status, hdr, resp.read())
                ev_id: str | None = None
                ev_name = "message"
                data_lines: list[str] = []
                try:
                    while True:
                        raw = resp.readline()
                        if not raw:
                            break  # the server closed the stream
                        line = raw.decode("utf-8", "replace").rstrip("\r\n")
                        if line == "":
                            if data_lines or ev_id is not None:
                                text = "\n".join(data_lines)
                                try:
                                    data: Any = json.loads(text, parse_float=Decimal)
                                except ValueError:
                                    data = text
                                if ev_id is not None:
                                    last = ev_id
                                yield Event(ev_id, ev_name, data, retry_ms)
                            ev_id, ev_name, data_lines = None, "message", []
                            continue
                        if line.startswith(":"):
                            continue
                        name, _, value = line.partition(":")
                        if value.startswith(" "):
                            value = value[1:]
                        if name == "id":
                            ev_id = value
                        elif name == "event":
                            ev_name = value
                        elif name == "data":
                            data_lines.append(value)
                        elif name == "retry" and value.isdigit():
                            retry_ms = int(value)
                except (socket.timeout, TimeoutError):
                    if idle_timeout is not None:
                        return
                    raise ConnectionFailed("the event stream timed out")
                except (OSError, http.client.HTTPException) as e:
                    if not reconnect:
                        raise ConnectionFailed(f"the event stream broke: {e}") from e
            finally:
                conn.close()
            if not reconnect:
                return
            reconnects += 1
            if max_reconnects is not None and reconnects > max_reconnects:
                return
            time.sleep(max(0.0, retry_ms / 1000.0))


    # ---- the change feed -------------------------------------------------------------------

    def changes(
        self,
        db: str,
        *,
        since: int | None = None,
        page_size: int | None = None,
        cursor: str | None = None,
        file: str | None = None,
    ) -> ChangePage:
        """The record changes you may read after the sequence number ``since`` (exclusive; None: the oldest kept),
        oldest first, a page at a time: pass ``page.next`` as ``cursor`` for the page after it (``next`` is None on the last page;
        poll again with the last ``seq`` you read as ``since``).  ``file`` keeps one file's changes.  A ``since`` older than the
        feed keeps (the database setting ``changes_keep``) raises :class:`~webmv.errors.ChangesGap`: read the records again."""
        d = self._json("GET", f"/dbs/{_quote(db)}/changes", query={"since": since, "page_size": page_size, "cursor": cursor, "file": file})
        return ChangePage([Change(c["seq"], c["file"], c["id"], c["action"], c.get("etag"), c["at"]) for c in d["items"]], d.get("next"))

    def iter_changes(self, db: str, *, since: int | None = None, page_size: int = 100, file: str | None = None) -> Iterator[Change]:
        """Every change after ``since`` up to now, page by page."""
        cursor: str | None = None
        while True:
            page = self.changes(db, since=since, page_size=page_size, cursor=cursor, file=file)
            yield from page.changes
            if page.next is None:
                return
            cursor = page.next

    def changes_head(self, db: str) -> int:
        """The sequence number of the newest change you may read (0 when there is none): the place to follow from."""
        last = 0
        for c in self.iter_changes(db, page_size=1000):
            last = c.seq
        return last

    def follow_changes(
        self,
        db: str,
        *,
        since: int | str | None = None,
        idle_timeout: float | None = None,
        reconnect: bool = False,
        max_reconnects: int | None = None,
    ) -> Iterator[Event]:
        """The live tail of the change feed (Server-Sent Events): a ``record`` event for each change, its ``id`` the
        sequence number; resumes after ``since``.  See :meth:`events` for ``reconnect`` and ``idle_timeout``."""
        return self.events(db, last_event_id=since, idle_timeout=idle_timeout, reconnect=reconnect, max_reconnects=max_reconnects, _route="changes")

    # ---- operations ------------------------------------------------------------------------

    def start_operation(self, method: str, path: str, *, json_body: Any = None) -> Operation:
        """Ask a long route (a job run, an index build, a bulk run, an audit verify, a deploy or a promote) to run as an
        operation: ``path`` is the route's path under ``/api/v1``.  Returns at once; poll :meth:`operation`."""
        d = self._json(method, path, json_body=json_body, headers={"Prefer": "respond-async"})
        return Operation.from_json(d)

    def operation(self, db: str, id: str) -> Operation:
        """An operation of yours: its state, progress and, once finished, its result or problem."""
        return Operation.from_json(self._json("GET", f"/dbs/{_quote(db)}/operations/{_quote(id)}"))

    def cancel_operation(self, db: str, id: str) -> Operation:
        """Cancel a queued or running operation (a finished one raises :class:`~webmv.errors.OperationFinished`)."""
        return Operation.from_json(self._json("POST", f"/dbs/{_quote(db)}/operations/{_quote(id)}/cancel", json_body={}))

    def wait_operation(self, db: str, id: str, *, timeout: float = 60.0, poll: float = 0.2) -> Operation:
        """Poll an operation until it has finished (or ``timeout`` seconds passed: the last state is returned)."""
        end = time.monotonic() + timeout
        while True:
            op = self.operation(db, id)
            if op.finished or time.monotonic() >= end:
                return op
            time.sleep(poll)

    def verify_audit_async(self, db: str) -> Operation:
        """Start the audit verification of ``db`` as an operation (an administrator in admin mode)."""
        return self.start_operation("GET", f"/dbs/{_quote(db)}/audit/verify")

    # ---- exports ---------------------------------------------------------------------------

    def export_records(
        self,
        db: str,
        file: str,
        *,
        format: str = "ndjson",
        where: str | None = None,
        fields: Sequence[str] | None = None,
        prefix: str | None = None,
    ) -> Iterator[Any]:
        """Stream every record of ``file`` from one snapshot.  ``format="ndjson"`` yields each record as a dict;
        ``format="csv"`` yields each row as a list of cells (the header row first).  The server ends the stream with a
        closing line; a stream that stops without it raises :class:`ExportIncomplete` (what was yielded is not the whole file)."""
        if format not in ("ndjson", "csv"):
            raise ValueError("format is ndjson or csv")
        accept = "application/x-ndjson" if format == "ndjson" else "text/csv"
        query = {"where": where, "fields": ",".join(fields) if fields else None, "prefix": prefix}
        conn, resp = self._send("GET", self._rec_path(db, file), query=query, accept=accept)
        try:
            if resp.status != 200:
                hdr = {k.lower(): v for k, v in resp.getheaders()}
                raise error_from_response(resp.status, hdr, resp.read())
            try:
                if format == "ndjson":
                    closed = False
                    for raw in resp:
                        line = raw.decode("utf-8").strip()
                        if not line:
                            continue
                        obj = json.loads(line, parse_float=Decimal)
                        if isinstance(obj, dict) and obj.get("end") == "complete" and "id" not in obj:
                            closed = True
                            continue
                        if closed:
                            raise ExportIncomplete("data after the closing line")
                        yield obj
                    if not closed:
                        raise ExportIncomplete("the export ended without its closing line")
                else:
                    import csv as _csv
                    import io

                    text = io.TextIOWrapper(resp, encoding="utf-8", newline="")
                    closed = False
                    for row in _csv.reader(text):
                        if row and row[0] == "#end":
                            closed = True
                            continue
                        yield row
                    if not closed:
                        raise ExportIncomplete("the export ended without its closing line")
            except (OSError, http.client.HTTPException) as e:
                raise ExportIncomplete(f"the export was cut short: {e}") from e
        finally:
            conn.close()


def _file_info(x: Mapping[str, Any]) -> FileInfo:
    return FileInfo(
        name=x["name"],
        sensitive=bool(x.get("sensitive", False)),
        encrypted=tuple(x.get("encrypted", [])),
        rights=tuple(x.get("rights", [])),
    )
