# WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

"""``python3 -m webmv`` (or ``wmv-py``): a small command line for scripts.

The token comes from the environment (``WMV_TOKEN``) and from nowhere else: an argument would
show in the process list and in shell history.  The server comes from ``--url`` / ``--socket`` or
``WMV_URL`` / ``WMV_SOCKET``; the database from ``--db`` or ``WMV_DB``.  An old ``TFMD_*`` name set
without its ``WMV_*`` successor is refused, naming the new one.

Exit status: 0 success, 1 the server refused (the problem document is printed on standard error),
2 a mistake in how the command was used or the server could not be reached.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from decimal import Decimal
from typing import Any, NoReturn, Sequence

from . import Client, WebMVError
from .client import dumps
from .errors import ApiError, Conflict


def _die(message: str) -> NoReturn:
    """A mistake in how the command was used: say so on standard error, exit status 2."""
    print(f"wmv-py: {message}", file=sys.stderr)
    raise SystemExit(2)


def _pairs(items: Sequence[str] | None, as_json: bool, what: str) -> dict[str, Any]:
    out: dict[str, Any] = {}
    for item in items or []:
        name, eq, value = item.partition("=")
        if not eq or not name:
            _die(f"{what} needs NAME=VALUE, not {item!r}")
        if as_json:
            try:
                out[name] = json.loads(value, parse_float=Decimal)
            except ValueError:
                _die(f"{what} {name}: not JSON: {value!r}")
        else:
            out[name] = value
    return out


def _parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(
        prog="python3 -m webmv",
        description="WebMV command line for scripts. The token is read from WMV_TOKEN, never from an argument.",
    )
    where = p.add_mutually_exclusive_group()
    where.add_argument("--url", help="server address, e.g. https://webmv.example.com (default: $WMV_URL)")
    where.add_argument("--socket", help="path of the server's Unix socket (default: $WMV_SOCKET)")
    p.add_argument("--cafile", help="PEM file of the CA that signed the server certificate (default: $WMV_CAFILE)")
    p.add_argument("--db", help="database name (default: $WMV_DB)")
    sub = p.add_subparsers(dest="cmd", required=True)

    sub.add_parser("databases", help="list the databases the token may use")
    sub.add_parser("whoami", help="who the token is: user, role, scopes, rights, expiry, gates and quotas")
    ch = sub.add_parser("changes", help="the record changes after a sequence number (the change feed); prints {items, next}")
    ch.add_argument("--since", type=int, help="the sequence number of the last change seen (default: the oldest kept)")
    ch.add_argument("--page-size", type=int, help="how many changes at most")
    ch.add_argument("--cursor", help="the `next` of the previous page")
    ch.add_argument("--file", help="only this file's changes")
    ex = sub.add_parser("export", help="stream every record of a file as NDJSON (one record a line) or CSV, checking the closing line")
    ex.add_argument("file")
    ex.add_argument("--format", choices=("ndjson", "csv"), default="ndjson")
    ex.add_argument("--where", help="only records that satisfy this condition")
    sub.add_parser("files", help="list the files of the database")

    g = sub.add_parser("get", help="read one record; prints {id, etag, fields, masked, invalid}")
    g.add_argument("file")
    g.add_argument("id")

    def _fields_args(sp: argparse.ArgumentParser) -> None:
        src = sp.add_mutually_exclusive_group(required=True)
        src.add_argument("--fields-json", metavar="JSON", help="the fields by name, e.g. '{\"NAME\": \"Acme\", \"TAGS\": [\"a\", \"b\"]}' ('-' reads standard input)")
        src.add_argument("--field", action="append", metavar="NAME=TEXT", help="one field's text; repeat for each field")

    w = sub.add_parser("put", help="write a whole record (the fields not sent become empty); needs --if-match ETAG (replace) or --create")
    w.add_argument("file")
    w.add_argument("id")
    _fields_args(w)
    cond = w.add_mutually_exclusive_group(required=True)
    cond.add_argument("--if-match", metavar="ETAG", help="replace the record that has this ETag")
    cond.add_argument("--create", action="store_true", help="create only; refused if the record exists")

    pt = sub.add_parser("patch", help="change only the fields sent; needs --if-match ETAG")
    pt.add_argument("file")
    pt.add_argument("id")
    _fields_args(pt)
    pt.add_argument("--if-match", metavar="ETAG", required=True, help="change the record that has this ETag")

    q = sub.add_parser("query", help="run a query sentence; values go in --param, never in the sentence")
    q.add_argument("sentence", help="e.g. 'LIST ORDERS AMOUNT WHERE STATUS = :s'")
    q.add_argument("--param", action="append", metavar="NAME=TEXT", help="a text value for :NAME")
    q.add_argument("--param-json", action="append", metavar="NAME=JSON", help="a number, boolean or list for :NAME")
    q.add_argument("--format", choices=("json", "text"), default="json", help="the form of the answer (json as the API gives it)")
    q.add_argument("--as", dest="as_kind", choices=("csv",), help="the document to make: csv")
    q.add_argument("--all-pages", action="store_true", help="json: read every page of a held answer")

    c = sub.add_parser("call", help="call an API subroutine; prints {out, output}")
    c.add_argument("name")
    c.add_argument("--arg", action="append", metavar="NAME=TEXT", help="a text argument")
    c.add_argument("--arg-json", action="append", metavar="NAME=JSON", help="a number, boolean or JSON argument")
    c.add_argument("--version", type=int, help="run this stored candidate version instead of the live one")
    return p


def _env(name: str) -> str | None:
    """The value of ``WMV_NAME``.  An old ``TFMD_NAME`` set while the new one is not is refused,
    naming the new one (never silently ignored)."""
    new = os.environ.get(f"WMV_{name}")
    if new is None and os.environ.get(f"TFMD_{name}") is not None:
        _die(f"the variable TFMD_{name} was renamed: set WMV_{name} instead")
    return new


def _client(args: argparse.Namespace) -> Client:
    url = args.url or _env("URL")
    sock = args.socket or _env("SOCKET")
    if url and sock and not args.url and not args.socket:
        _die("both WMV_URL and WMV_SOCKET are set; name one with --url or --socket")
    target = url if args.url or (url and not args.socket) else sock
    if not target:
        _die("say where the server is: --url / --socket, or WMV_URL / WMV_SOCKET")
    token = _env("TOKEN")
    if not token:
        _die("set WMV_TOKEN to an API token (it is never taken from an argument)")
    try:
        return Client(target, token=token, cafile=args.cafile or _env("CAFILE"))
    except ValueError as e:
        _die(str(e))


def _db(args: argparse.Namespace) -> str:
    db = args.db or _env("DB")
    if not db:
        _die("name the database: --db NAME or WMV_DB")
    return db


def main(argv: Sequence[str] | None = None) -> int:
    args = _parser().parse_args(argv)
    try:
        client = _client(args)
        out: Any
        if args.cmd == "databases":
            out = [d.__dict__ for d in client.databases()]
        elif args.cmd == "whoami":
            w = client.whoami(db=args.db or _env("DB"))
            out = {
                "user": w.user,
                "kind": w.kind,
                "db": w.db,
                "role": w.role,
                "scopes": list(w.scopes),
                "rights": list(w.rights),
                "expires_at": w.expires_at,
                "gates": w.gates,
                "quotas": w.quotas,
            }
        elif args.cmd == "changes":
            page = client.changes(_db(args), since=args.since, page_size=args.page_size, cursor=args.cursor, file=args.file)
            out = {"items": [c.__dict__ for c in page.changes], "next": page.next}
        elif args.cmd == "export":
            # a record a line (or a CSV row a line), written as it arrives; a stream cut short is an error (exit 2)
            for item in client.export_records(_db(args), args.file, format=args.format, where=args.where):
                if args.format == "ndjson":
                    sys.stdout.write(dumps(item) + "\n")
                else:
                    import csv

                    csv.writer(sys.stdout, lineterminator="\n").writerow(item)
            return 0
        elif args.cmd == "files":
            out = [{"name": f.name, "sensitive": f.sensitive, "encrypted": list(f.encrypted), "rights": list(f.rights)} for f in client.files(_db(args))]
        elif args.cmd == "get":
            out = client.get_record(_db(args), args.file, args.id).to_json()
        elif args.cmd in ("put", "patch"):
            if args.fields_json is not None:
                text = sys.stdin.read() if args.fields_json == "-" else args.fields_json
                try:
                    fields = json.loads(text)
                except ValueError as e:
                    _die(f"--fields-json is not JSON: {e}")
                if not isinstance(fields, dict):
                    _die("--fields-json is an object of field names to values")
            else:
                fields = _pairs(args.field, False, "--field")
            if args.cmd == "put":
                w = client.put_record(_db(args), args.file, args.id, fields, if_match=args.if_match, create_only=args.create)
            else:
                w = client.patch_record(_db(args), args.file, args.id, fields, if_match=args.if_match)
            out = {"id": w.id, "etag": w.etag, "created": w.created}
        elif args.cmd == "query":
            params = _pairs(args.param, False, "--param")
            params.update(_pairs(args.param_json, True, "--param-json"))
            if args.as_kind == "csv":
                sys.stdout.write(client.query_csv(_db(args), args.sentence, params=params))
                return 0
            if args.all_pages:
                pages = list(client.query_pages(_db(args), args.sentence, params=params))
                out = {
                    "columns": pages[0].columns,
                    "rows": [r for pg in pages for r in pg.rows],
                    "row_count": pages[0].row_count,
                }
            else:
                r = client.query(_db(args), args.sentence, params=params)
                out = r.raw
        elif args.cmd == "call":
            a = _pairs(args.arg, False, "--arg")
            a.update(_pairs(args.arg_json, True, "--arg-json"))
            cr = client.call(_db(args), args.name, a, version=args.version)
            out = {"out": cr.out, "output": cr.output}
        else:  # pragma: no cover - argparse refuses unknown commands
            _die(f"unknown command {args.cmd}")
        print(dumps(out))
        return 0
    except ApiError as e:
        body = dict(e.problem) or {"status": e.status, "code": e.code, "detail": e.detail}
        print(dumps(body), file=sys.stderr)
        if isinstance(e, Conflict) and e.etag:
            print(f"wmv-py: {e.code}: the record is now at ETag {e.etag}", file=sys.stderr)
        if e.request_id:
            print(f"wmv-py: request {e.request_id}", file=sys.stderr)
        return 1
    except WebMVError as e:
        print(f"wmv-py: {e}", file=sys.stderr)
        return 2
    except (ValueError, TypeError) as e:
        print(f"wmv-py: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
