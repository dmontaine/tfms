# WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

"""Errors.

The server answers every failure with ``application/problem+json`` (RFC 9457) and a stable
``code`` such as ``record.conflict``.  This module maps the code (and, for a code it does not
know, the HTTP status) to an exception class.  Program on the class or on ``.code``, never on
the ``detail`` text.  Nothing is swallowed: an unexpected answer is still an :class:`ApiError`.

The classes::

    ApiError                      any answer >= 300
      BadRequest (400)              QueryError (400 query.*)
      Unauthorized (401)
      Forbidden (403)               PermissionDenied (403 permission.denied: .reason, .gate)
      NotFound (404)
      StateConflict (409)           RecordExists (412 / 409 record.duplicate)
      Conflict (412)                the record changed (record.conflict): .current, .etag, .index
      Unprocessable (422)           DeployRejected (422 deploy.*)
      LockTimeout (423)
      PreconditionRequired (428)
      RateLimited (429)             .retry_after
      ServerError (5xx)
"""

from __future__ import annotations

from typing import Any, Mapping

__all__ = [
    "WebMVError",
    "ConnectionFailed",
    "ApiError",
    "BadRequest",
    "QueryError",
    "Unauthorized",
    "Forbidden",
    "PermissionDenied",
    "NotFound",
    "StateConflict",
    "RecordExists",
    "Conflict",
    "PreconditionRequired",
    "LockTimeout",
    "Unprocessable",
    "DeployRejected",
    "RateLimited",
    "ServerError",
    "error_from_response",
]


class WebMVError(Exception):
    """Base of every error this package raises on purpose."""


class ConnectionFailed(WebMVError):
    """The server could not be reached, or the connection broke (including a TLS failure)."""


class ApiError(WebMVError):
    """The server answered with an error.

    Attributes:
        status: the HTTP status.
        code: the stable machine code (``record.not_found``); ``http.<status>`` when the answer
            was not a problem document (for example from a proxy).
        title, detail: the problem document's words (for people; never program on them).
        problem: the whole problem document, every member the server sent.
        headers: the response headers, lower-case names.
        request_id: the ``X-Request-Id`` of the answer (the problem's ``instance``): quote it
            when you ask an administrator to look the request up in the log.
    """

    def __init__(
        self,
        status: int,
        code: str,
        detail: str = "",
        *,
        title: str = "",
        problem: Mapping[str, Any] | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> None:
        self.status = status
        self.code = code
        self.detail = detail
        self.title = title
        self.problem: dict[str, Any] = dict(problem or {})
        self.headers: dict[str, str] = dict(headers or {})
        rid = self.headers.get("x-request-id") or self.problem.get("instance")
        self.request_id: str | None = rid if isinstance(rid, str) and rid else None
        super().__init__(f"{status} {code}: {detail}" if detail else f"{status} {code}")

    @property
    def position(self) -> dict[str, int] | None:
        """For a query error: ``{"offset", "length"}`` of the offending word in the sentence."""
        pos = self.problem.get("position")
        return pos if isinstance(pos, dict) else None

    @property
    def suggestions(self) -> list[str]:
        """The server's suggested corrections (a query word, a field name)."""
        s = self.problem.get("suggestions")
        return list(s) if isinstance(s, list) else []

    @property
    def field(self) -> str | None:
        """The field (or setting, or member) the problem is about, when the server names one."""
        f = self.problem.get("field")
        return f if isinstance(f, str) else None

    @property
    def pointer(self) -> str | None:
        """A JSON Pointer to the part of the request body at fault (a failed batch's item: ``/items/2``), or None."""
        p = self.problem.get("pointer")
        return p if isinstance(p, str) else None


class BadRequest(ApiError):
    """400: the request was malformed (``request.invalid``)."""


class QueryError(BadRequest):
    """400 ``query.*``: the sentence or tree is wrong; see ``position`` and ``suggestions``."""


class Unauthorized(ApiError):
    """401: no token, a wrong or expired token (``auth.required``, ``auth.token_invalid``)."""


class Forbidden(ApiError):
    """403 that is not about permission (``auth.csrf``), and the base of :class:`PermissionDenied`."""


class PermissionDenied(Forbidden):
    """403 ``permission.denied``.  ``reason`` says why: ``role``, ``grant``, ``scope`` (the token
    lacks a scope: make a new token that names it), ``admin_mode``, ``row_scope``, ``field`` (an
    encrypted field the person may not decrypt), ``gate`` or ``sensitive``.  For ``gate``,
    ``gate`` names the closed switch (``api``, ``ai``, ``apps_enabled`` ...) an administrator opens."""

    @property
    def reason(self) -> str | None:
        r = self.problem.get("reason")
        return r if isinstance(r, str) else None

    @property
    def gate(self) -> str | None:
        g = self.problem.get("gate")
        return g if isinstance(g, str) else None


class NotFound(ApiError):
    """404: no such database, file, record, program, held result ... (``*.not_found``)."""


class StateConflict(ApiError):
    """409: the request clashes with the state of the server (``file.exists``,
    ``file.undescribed``, ``integrity.violation``, ``catalog.exists`` ...)."""


class RecordExists(StateConflict):
    """412 (a create-only write, ``If-None-Match: *``) or 409 ``record.duplicate``: you asked to create a record and it is already there.  Read it
    (``id`` names it) or replace it with ``if_match``."""

    @property
    def id(self) -> str | None:
        i = self.problem.get("id")
        return i if isinstance(i, str) else None


class Conflict(ApiError):
    """412 ``record.conflict``: an ``If-Match`` precondition failed, the record changed since you
    read it.

    Attributes:
        current: the record as it is now (a :class:`webmv.records.Record` with its ETag), or None
            (the record no longer exists).
        etag: the current ETag, quoted as the server sent it, or None.
        index: for a transaction, the zero-based index of the operation that failed, else None
            (``op`` is the same number).
    """

    def __init__(self, *args: Any, **kwargs: Any) -> None:
        super().__init__(*args, **kwargs)
        # Imported here: records.py does not import errors, but keep the dependency one way.
        from .records import Record

        cur = self.problem.get("current")
        etag = self.problem.get("etag")
        self.etag: str | None = etag if isinstance(etag, str) else None
        self.current: Record | None = (
            Record.from_json(cur, etag=self.etag) if isinstance(cur, dict) and "fields" in cur else None
        )
        idx = self.problem.get("index")
        op = self.problem.get("op")
        self.index: int | None = idx if isinstance(idx, int) and not isinstance(idx, bool) else None
        if self.index is None and self.pointer and self.pointer.startswith("/items/") and self.pointer[7:].isdigit():
            self.index = int(self.pointer[7:])  # the batch's failing item, by its JSON Pointer
        self.op: int | None = op if isinstance(op, int) and not isinstance(op, bool) else self.index


class Gone(ApiError):
    """410: what you ask for is no longer kept (``changes.gap``: the change feed does not reach back that far;
    read the records again and start the feed from the newest sequence number)."""


class ChangesGap(Gone):
    """410 ``changes.gap``."""


class OperationFinished(StateConflict):
    """409 ``operation.finished``: the operation is over, so it cannot be cancelled."""


class NotAcceptable(ApiError):
    """406: the route cannot answer in any of the formats the ``Accept`` header names."""


class PreconditionRequired(ApiError):
    """428 ``precondition.required``: replacing or deleting needs ``If-Match`` with the ETag."""


class LockTimeout(ApiError):
    """423 ``lock.timeout`` / ``lock.held``: another session holds the lock (and the wait ran out)."""


class Unprocessable(ApiError):
    """422: the request was understood and refused (``field.unknown``, ``field.invalid``,
    ``settings.invalid``, ``scope.retired`` ...).  ``field`` and ``suggestions`` help."""


class IdempotencyMismatch(Unprocessable):
    """422 ``idempotency.mismatch``: the ``Idempotency-Key`` was used for another request."""


class DeployRejected(Unprocessable):
    """422 ``deploy.compile_errors`` / ``deploy.project_errors``: nothing was stored.

    ``diagnostics`` lists every problem as ``{file, line, column, code, severity, message, fix}``.
    """

    @property
    def diagnostics(self) -> list[dict[str, Any]]:
        d = self.problem.get("diagnostics")
        return list(d) if isinstance(d, list) else []


class RateLimited(ApiError):
    """429 (``rate.limited``, ``auth.locked``, ``ai.limit`` ...).  ``retry_after`` is the seconds
    the server asks you to wait (from ``Retry-After``), or None."""

    def __init__(self, *args: Any, **kwargs: Any) -> None:
        super().__init__(*args, **kwargs)
        ra = self.headers.get("retry-after")
        self.retry_after: float | None
        try:
            self.retry_after = float(ra) if ra is not None else None
        except ValueError:
            self.retry_after = None


class ServerError(ApiError):
    """5xx: the server failed (``server.internal``)."""


# Exact codes first, then the status.  The code is the contract; the status is the fallback.
_BY_CODE: dict[str, type[ApiError]] = {
    "permission.denied": PermissionDenied,
    "record.conflict": Conflict,
    "record.duplicate": RecordExists,
    "precondition.required": PreconditionRequired,
    "deploy.compile_errors": DeployRejected,
    "deploy.project_errors": DeployRejected,
    "changes.gap": ChangesGap,
    "operation.finished": OperationFinished,
    "idempotency.mismatch": IdempotencyMismatch,
}

_BY_STATUS: dict[int, type[ApiError]] = {
    400: BadRequest,
    401: Unauthorized,
    403: Forbidden,
    404: NotFound,
    409: StateConflict,
    406: NotAcceptable,
    410: Gone,
    412: Conflict,
    422: Unprocessable,
    423: LockTimeout,
    428: PreconditionRequired,
    429: RateLimited,
}


def error_from_response(status: int, headers: Mapping[str, str], body: bytes) -> ApiError:
    """Build the exception for an error response (status >= 300)."""
    import json

    problem: dict[str, Any] = {}
    try:
        parsed = json.loads(body.decode("utf-8")) if body else {}
        if isinstance(parsed, dict):
            problem = parsed
    except (ValueError, UnicodeDecodeError):
        problem = {}
    code = problem.get("code")
    if not isinstance(code, str) or not code:
        code = f"http.{status}"
    detail = problem.get("detail")
    if not isinstance(detail, str):
        detail = body[:200].decode("utf-8", "replace") if body and not problem else ""
    title = problem.get("title") if isinstance(problem.get("title"), str) else ""
    cls = _BY_CODE.get(code)
    if cls is None:
        if status == 404 or code.endswith("not_found"):
            cls = NotFound  # also query.result_not_found: a held answer that expired
        elif code.startswith("query.") and status == 400:
            cls = QueryError
        elif status >= 500:
            cls = ServerError
        else:
            cls = _BY_STATUS.get(status, ApiError)
    return cls(status, code, detail, title=title, problem=problem, headers=headers)
