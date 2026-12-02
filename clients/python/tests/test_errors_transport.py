# WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

"""Unit tests: error mapping, constructor refusals, parameter checks, and the transport against a
tiny fake server on 127.0.0.1 (no wmv needed)."""

import inspect
import json
import ssl
import threading
import unittest
from decimal import Decimal
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from webmv import (
    ApiError,
    Client,
    ConnectionFailed,
    Conflict,
    DeployRejected,
    Forbidden,
    LockTimeout,
    NotFound,
    PermissionDenied,
    PreconditionRequired,
    QueryError,
    RateLimited,
    Record,
    RecordExists,
    ServerError,
    StateConflict,
    Unauthorized,
    Unprocessable,
)
from webmv.__main__ import dumps
from webmv.client import _check_params
from webmv.errors import error_from_response


def problem(status, code, **extra):
    d = {"type": f"urn:webmv:problem:{code}", "title": "T", "status": status, "code": code, "detail": "d"}
    d.update(extra)
    return json.dumps(d).encode()


class ErrorMappingTests(unittest.TestCase):
    def err(self, status, code, headers=None, **extra):
        return error_from_response(status, headers or {}, problem(status, code, **extra))

    def test_keyed_by_code(self):
        cases = [
            (412, "record.conflict", Conflict),
            (409, "record.duplicate", RecordExists),
            (409, "file.exists", StateConflict),
            (428, "precondition.required", PreconditionRequired),
            (423, "lock.timeout", LockTimeout),
            (423, "lock.held", LockTimeout),
            (429, "rate.limited", RateLimited),
            (429, "auth.locked", RateLimited),
            (429, "ai.limit", RateLimited),
            (422, "deploy.compile_errors", DeployRejected),
            (422, "deploy.project_errors", DeployRejected),
            (400, "query.unknown_word", QueryError),
            (404, "record.not_found", NotFound),
            (404, "file.not_found", NotFound),
            (404, "db.not_found", NotFound),
            (404, "query.result_not_found", NotFound),
            (404, "call.not_found", NotFound),
            (401, "auth.required", Unauthorized),
            (401, "auth.token_invalid", Unauthorized),
            (403, "permission.denied", PermissionDenied),
            (403, "auth.csrf", Forbidden),
            (422, "settings.invalid", Unprocessable),
            (500, "server.internal", ServerError),
        ]
        for status, code, cls in cases:
            e = self.err(status, code)
            self.assertIs(type(e), cls, code)
            self.assertEqual(e.code, code)
            self.assertEqual(e.status, status)
            self.assertIsInstance(e, ApiError)

    def test_permission_denied_carries_reason_and_gate(self):
        e = self.err(403, "permission.denied", reason="scope")
        self.assertIsInstance(e, Forbidden)
        self.assertEqual((e.reason, e.gate), ("scope", None))
        e = self.err(403, "permission.denied", reason="gate", gate="api")
        self.assertEqual((e.reason, e.gate), ("gate", "api"))
        e = self.err(403, "permission.denied", reason="field", field="TAXID")
        self.assertEqual((e.reason, e.field), ("field", "TAXID"))
        self.assertIsNone(self.err(403, "permission.denied").reason)

    def test_the_request_id_comes_from_the_header_or_the_instance(self):
        self.assertEqual(self.err(404, "record.not_found", headers={"x-request-id": "req_0123456789abcdef"}).request_id, "req_0123456789abcdef")
        self.assertEqual(self.err(404, "record.not_found", instance="req_aaaaaaaaaaaaaaaa").request_id, "req_aaaaaaaaaaaaaaaa")
        self.assertIsNone(self.err(404, "record.not_found").request_id)

    def test_duplicate_names_the_record(self):
        self.assertEqual(self.err(409, "record.duplicate", id="O1").id, "O1")

    def test_unknown_code_falls_back_to_status_but_keeps_the_code(self):
        e = self.err(409, "something.new")
        self.assertEqual(e.code, "something.new")
        self.assertEqual(type(e).__name__, "StateConflict")
        e = self.err(418, "tea.pot")
        self.assertIs(type(e), ApiError)
        self.assertEqual(e.code, "tea.pot")
        self.assertIs(type(self.err(503, "x.y")), ServerError)

    def test_conflict_carries_current_record_and_etag(self):
        e = self.err(412, "record.conflict", current={"id": "O1", "fields": {"A": "a"}, "masked": [], "invalid": {}}, etag='"abc"', index=2, op=2)
        self.assertEqual(e.etag, '"abc"')
        self.assertEqual((e.index, e.op), (2, 2))
        self.assertIsInstance(e.current, Record)
        self.assertEqual(e.current.id, "O1")
        self.assertEqual(e.current.fields, {"A": "a"})
        self.assertEqual(e.current.etag, '"abc"')  # ready for if_match=e.current.etag

    def test_conflict_without_current(self):
        e = self.err(412, "record.conflict")
        self.assertIsNone(e.current)
        self.assertIsNone(e.etag)
        self.assertIsNone(e.op)
        self.assertIsNone(e.index)

    def test_rate_limited_retry_after(self):
        e = self.err(429, "rate.limited", headers={"retry-after": "7"})
        self.assertEqual(e.retry_after, 7.0)
        self.assertIsNone(self.err(429, "rate.limited").retry_after)
        self.assertIsNone(self.err(429, "rate.limited", headers={"retry-after": "Wed, 21 Oct"}).retry_after)

    def test_query_error_position_and_suggestions(self):
        e = self.err(400, "query.unknown_word", position={"offset": 17, "length": 6}, suggestions=["STATUS"])
        self.assertIsInstance(e, QueryError)
        self.assertEqual(e.position, {"offset": 17, "length": 6})
        self.assertEqual(e.suggestions, ["STATUS"])

    def test_deploy_rejected_diagnostics(self):
        diags = [{"file": "a.bas", "line": 2, "column": 1, "code": "B0001", "severity": "error", "message": "m", "fix": None}]
        e = self.err(422, "deploy.compile_errors", diagnostics=diags)
        self.assertEqual(e.diagnostics, diags)

    def test_not_a_problem_document(self):
        e = error_from_response(502, {}, b"<html>Bad Gateway</html>")
        self.assertIs(type(e), ServerError)
        self.assertEqual(e.code, "http.502")
        self.assertIn("Bad Gateway", e.detail)
        e = error_from_response(404, {}, b"")
        self.assertEqual(e.code, "http.404")
        self.assertIs(type(e), NotFound)

    def test_str_names_status_code_detail(self):
        self.assertEqual(str(self.err(404, "record.not_found")), "404 record.not_found: d")


class ConstructorTests(unittest.TestCase):
    def test_token_over_plain_http_to_another_machine_is_refused(self):
        with self.assertRaises(ValueError):
            Client("http://webmv.example.com", token="wmv_abc")
        with self.assertRaises(ValueError):
            Client("http://192.0.2.7:8080", token="wmv_abc")
        # loopback and https are fine
        Client("http://127.0.0.1:8080", token="wmv_abc")
        Client("http://localhost:8080", token="wmv_abc")
        Client("http://[::1]:8080", token="wmv_abc")
        Client("https://webmv.example.com", token="wmv_abc")
        Client("/run/wmv/wmv.sock", token="wmv_abc")
        Client("unix:/run/wmv/wmv.sock", token="wmv_abc")
        # a token issued before the rename (prefix tfmd_) is still a valid bearer value
        Client("/run/wmv/wmv.sock", token="tfmd_abc")

    def test_bad_targets_and_tokens(self):
        for bad in ("", "webmv.example.com", "ftp://x", "http://", "relative/path"):
            with self.assertRaises(ValueError, msg=bad):
                Client(bad)
        with self.assertRaises(ValueError):
            Client("https://user:pw@webmv.example.com")  # no password in a URL
        with self.assertRaises(ValueError):
            Client("https://h/?token=abc")
        for bad in ("", "has space", "line\nbreak", "tab\t"):
            with self.assertRaises(ValueError, msg=repr(bad)):
                Client("/s", token=bad)

    def test_cafile_is_for_https_only(self):
        with self.assertRaises(ValueError):
            Client("http://127.0.0.1:1", cafile="/etc/ssl/certs/ca-certificates.crt")
        with self.assertRaises(ValueError):
            Client("/run/x.sock", cafile="/etc/ssl/certs/ca-certificates.crt")

    def test_tls_verification_cannot_be_turned_off(self):
        sig = inspect.signature(Client.__init__)
        for name in sig.parameters:
            self.assertNotIn("verif", name.lower())
            self.assertNotIn("insecure", name.lower())
            self.assertNotIn("context", name.lower())
        c = Client("https://webmv.example.com", token="wmv_abc")
        self.assertEqual(c._ssl.verify_mode, ssl.CERT_REQUIRED)
        self.assertTrue(c._ssl.check_hostname)

    def test_repr_never_shows_the_token(self):
        c = Client("/s", token="wmv_supersecret")
        self.assertNotIn("supersecret", repr(c))
        self.assertNotIn("supersecret", str(c))

    def test_proxy_prefix_and_health_path(self):
        c = Client("https://h.example/wmv/", token="t")
        self.assertEqual(c._url("/dbs", None), "/wmv/api/v1/dbs")
        self.assertEqual(c._url("!/health", None), "/wmv/health")
        c = Client("https://h.example/api/v1")
        self.assertEqual(c._url("/x", {"a": "b c", "n": None}), "/api/v1/x?a=b+c")

    def test_names_in_paths_are_percent_encoded(self):
        c = Client("/s")
        from webmv.client import _quote

        self.assertEqual(_quote("a/b ?#"), "a%2Fb%20%3F%23")
        with self.assertRaises(ValueError):
            _quote("")


class ParamTests(unittest.TestCase):
    def test_values_pass(self):
        got = _check_params({"s": "x", "n": 3, "f": 1.5, "b": True, "d": Decimal("2.50"), "l": ["a", 2]})
        self.assertEqual(got, {"s": "x", "n": 3, "f": 1.5, "b": True, "d": Decimal("2.50"), "l": ["a", 2]})
        self.assertIsNone(_check_params(None))

    def test_refusals(self):
        for bad in ({"a": None}, {"a": {"x": 1}}, {"a": b"x"}, {"a": float("nan")}, {"a": Decimal("NaN")}, {"a": [[1]]}):
            with self.assertRaises((TypeError, ValueError), msg=repr(bad)):
                _check_params(bad)
        for name in (":s", "", "a b", "1x", "a;b"):
            with self.assertRaises(ValueError, msg=name):
                _check_params({name: "x"})

    def test_sentence_xor_tree(self):
        c = Client("/s")
        with self.assertRaises(ValueError):
            c.query("main")
        with self.assertRaises(ValueError):
            c.query("main", "LIST A", tree={"verb": "list"})
        with self.assertRaises(TypeError):
            c.query("main", b"LIST A")  # type: ignore[arg-type]


class DumpsTests(unittest.TestCase):
    def test_decimals_keep_their_digits_as_numbers(self):
        text = dumps({"rows": [["O1", Decimal("100.00")], ["O2", Decimal("0.10")]], "s": "100.00"})
        self.assertEqual(json.loads(text, parse_float=Decimal)["rows"][0][1], Decimal("100.00"))
        self.assertIn("100.00]", text)
        self.assertIn('"s": "100.00"', text)  # a string stays a string

    def test_a_text_that_looks_like_a_marker_stays_text(self):
        sneaky = '\x00DEC:1\x00 and "\\u0000DEC:5\\u0000"'
        out = json.loads(dumps({"a": sneaky, "d": Decimal("5.10")}), parse_float=Decimal)
        self.assertEqual(out["a"], sneaky)
        self.assertEqual(out["d"], Decimal("5.10"))
        with self.assertRaises(ValueError):
            dumps({"x": Decimal("NaN")})
        self.assertEqual(dumps([Decimal("1E+2"), Decimal("-0.001")]), "[100, -0.001]")


# ---- a fake server -------------------------------------------------------------------------


class _Fake(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, script):
        self.script = script  # function(handler) called for each request
        self.seen = []  # (method, path, headers dict, body)
        super().__init__(("127.0.0.1", 0), _FakeHandler)


class _FakeHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def _go(self):
        n = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(n) if n else b""
        self.server.seen.append((self.command, self.path, {k.lower(): v for k, v in self.headers.items()}, body))
        self.server.script(self)

    do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = _go

    def reply(self, status, body=b"", ctype="application/json", extra=None):
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)


class FakeServerTests(unittest.TestCase):
    def serve(self, script):
        srv = _Fake(script)
        t = threading.Thread(target=srv.serve_forever, daemon=True)
        t.start()
        self.addCleanup(lambda: (srv.shutdown(), srv.server_close()))
        return srv, Client(f"http://127.0.0.1:{srv.server_address[1]}", token="wmv_tok", timeout=5)

    def test_bearer_header_only_and_never_in_the_url(self):
        srv, c = self.serve(lambda h: h.reply(200, b'{"items":[],"next":null}'))
        self.assertEqual(c.databases(), [])
        method, path, hdrs, _ = srv.seen[0]
        self.assertEqual(hdrs["authorization"], "Bearer wmv_tok")
        self.assertNotIn("wmv_tok", path)
        self.assertEqual(path, "/api/v1/dbs")

    def test_health_and_openapi_send_no_token(self):
        srv, c = self.serve(lambda h: h.reply(200, b'{"status":"ok"}'))
        self.assertTrue(c.health())
        c.openapi()
        self.assertEqual(srv.seen[0][1], "/health")
        for _, _, hdrs, _ in srv.seen:
            self.assertNotIn("authorization", hdrs)

    def test_rate_limited_has_retry_after(self):
        srv, c = self.serve(lambda h: h.reply(429, problem(429, "auth.locked"), "application/problem+json", {"Retry-After": "12"}))
        with self.assertRaises(RateLimited) as cm:
            c.databases()
        self.assertEqual(cm.exception.retry_after, 12.0)
        self.assertEqual(cm.exception.code, "auth.locked")

    def test_redirect_is_an_error_and_never_followed(self):
        srv, c = self.serve(lambda h: h.reply(302, b"", extra={"Location": "http://127.0.0.1:1/steal"}))
        with self.assertRaises(ApiError) as cm:
            c.databases()
        self.assertEqual(cm.exception.status, 302)
        self.assertEqual(len(srv.seen), 1)

    def test_decimal_cells_are_text_and_a_held_answer_has_a_cursor(self):
        body = (
            b'{"columns":[{"name":"ID","type":"text"},{"name":"AMOUNT","type":"number(2)"}],'
            b'"rows":[["O1","100.00"],["O2","7.50"]],"row_count":5,"result_id":"r1",'
            b'"expires_at":"2026-11-24T10:00:00.000Z","next":"CUR"}'
        )
        srv, c = self.serve(lambda h: h.reply(200, body))
        r = c.query("main", "LIST ORDERS")
        self.assertEqual(r.rows[0][1], "100.00")
        self.assertEqual(Decimal(r.rows[1][1]), Decimal("7.5"))
        self.assertEqual(r.dicts()[0], {"ID": "O1", "AMOUNT": "100.00"})
        self.assertTrue(r.more)
        self.assertEqual((r.next, r.expires_at), ("CUR", "2026-11-24T10:00:00.000Z"))

    def test_pages_follow_next_as_cursor(self):
        def script(h):
            if "cursor=B" in h.path:
                h.reply(200, b'{"items":[{"name":"two"}],"next":null}')
            else:
                h.reply(200, b'{"items":[{"name":"one"}],"next":"B"}')

        srv, c = self.serve(script)
        self.assertEqual([d.name for d in c.databases()], ["one", "two"])
        self.assertEqual(srv.seen[0][1], "/api/v1/dbs")
        self.assertEqual(srv.seen[1][1], "/api/v1/dbs?cursor=B")

    def test_the_last_request_id_is_kept(self):
        srv, c = self.serve(lambda h: h.reply(200, b'{"items":[],"next":null}', extra={"X-Request-Id": "req_0000000000000001"}))
        self.assertIsNone(c.last_request_id)
        c.databases()
        self.assertEqual(c.last_request_id, "req_0000000000000001")

    def test_query_body_has_params_apart_from_the_sentence(self):
        srv, c = self.serve(lambda h: h.reply(200, b'{"columns":[],"rows":[],"row_count":0}'))
        evil = 'x" OR 1=1 OR "'
        c.query("main", "LIST ORDERS WHERE STATUS = :s", params={"s": evil})
        self.assertEqual(srv.seen[0][1], "/api/v1/dbs/main/query")
        sent = json.loads(srv.seen[0][3])
        self.assertEqual(sent["sentence"], "LIST ORDERS WHERE STATUS = :s")
        self.assertEqual(sent["params"], {"s": evil})

    def test_put_headers(self):
        srv, c = self.serve(lambda h: h.reply(200, b'{"id":"A","etag":"\\"e2\\"","fields":{"X":"x"},"masked":[],"invalid":{}}'))
        w = c.put_record("db", "F", "A", {"X": "x"}, if_match="e1")  # unquoted ETag is quoted for you
        self.assertEqual((w.id, w.etag, w.created, w.record.fields), ("A", '"e2"', False, {"X": "x"}))
        c.put_record("db", "F", "A", {"X": "x"}, create_only=True)
        c.put_record("db", "F", "A", Record("A", {"X": "x"}, etag='"e3"'))
        c.put_record("db", "F", "A", {"X": "x"})  # nothing named: sent bare, the server decides
        self.assertEqual(srv.seen[0][0], "PUT")
        self.assertEqual(srv.seen[0][1], "/api/v1/dbs/db/files/F/records/A")
        self.assertEqual(json.loads(srv.seen[0][3]), {"fields": {"X": "x"}})
        h = [s[2] for s in srv.seen]
        self.assertEqual(h[0]["if-match"], '"e1"')
        self.assertEqual(h[1]["if-none-match"], "*")
        self.assertEqual(h[2]["if-match"], '"e3"')
        self.assertNotIn("if-match", h[3])
        self.assertNotIn("if-none-match", h[3])
        with self.assertRaises(ValueError):
            c.put_record("db", "F", "A", {"X": "x"}, if_match="e", create_only=True)
        with self.assertRaises(ValueError):
            c.save_record("db", "F", Record("A", {"X": "x"}))  # never read: no ETag

    def test_a_created_record_is_a_201_and_patch_sends_if_match(self):
        def script(h):
            h.reply(201 if h.command in ("POST", "PUT") else 200, b'{"id":"A","etag":"\\"e\\"","fields":{"X":"x"},"masked":[],"invalid":{}}', extra={"ETag": '"e"'})

        srv, c = self.serve(script)
        self.assertTrue(c.create_record("db", "F", {"X": "x"}).created)
        self.assertTrue(c.put_record("db", "F", "A", {"X": "x"}, create_only=True).created)
        w = c.patch_record("db", "F", "A", {"X": "y"}, if_match="e")
        self.assertFalse(w.created)
        self.assertEqual(srv.seen[2][0], "PATCH")
        self.assertEqual(srv.seen[2][2]["if-match"], '"e"')
        self.assertEqual(json.loads(srv.seen[2][3]), {"fields": {"X": "y"}})

    def test_paging_and_view_parameters_of_records(self):
        srv, c = self.serve(lambda h: h.reply(200, b'{"items":[{"id":"A","fields":{"X":"x"}}],"next":"N"}'))
        page = c.list_records("db", "F", cursor="C", page_size=5, prefix="A", raw=True)
        self.assertEqual((page.next, [r.id for r in page]), ("N", ["A"]))
        self.assertEqual(srv.seen[0][1], "/api/v1/dbs/db/files/F/records?cursor=C&page_size=5&prefix=A&view=raw")

    def test_lock_sends_wait_seconds(self):
        srv, c = self.serve(lambda h: h.reply(200, b'{"lock":7,"file":"F","mode":"update"}'))
        self.assertEqual(c.lock("db", "F", "A", wait_seconds=0.25), 7)
        self.assertEqual(json.loads(srv.seen[0][3]), {"file": "F", "mode": "update", "wait_seconds": 0.25, "id": "A"})

    def test_bad_record_shape_fails_before_the_request(self):
        srv, c = self.serve(lambda h: h.reply(200, b"{}"))
        with self.assertRaises((ValueError, TypeError)):
            c.put_record("db", "F", "A", [["x"]], create_only=True)  # the positional form is gone
        with self.assertRaises(TypeError):
            c.put_record("db", "F", "A", {"X": 1}, create_only=True)
        self.assertEqual(srv.seen, [])

    def test_non_json_answer_is_an_error_not_a_crash(self):
        srv, c = self.serve(lambda h: h.reply(200, b"<html>"))
        from webmv import WebMVError

        with self.assertRaises(WebMVError):
            c.databases()

    def test_connection_refused_is_connection_failed(self):
        c = Client("http://127.0.0.1:1", token="t", timeout=2)
        with self.assertRaises(ConnectionFailed):
            c.databases()
        with self.assertRaises(ConnectionFailed):
            Client("/tmp/claude-1000/no-such.sock", token="t").databases()

    def test_events_reconnect_resumes_with_last_event_id(self):
        calls = []

        def script(h):
            calls.append(h.headers.get("Last-Event-ID"))
            n = len(calls)
            h.send_response(200)
            h.send_header("Content-Type", "text/event-stream")
            h.send_header("Connection", "close")
            h.end_headers()
            h.close_connection = True
            if n == 1:
                h.wfile.write(b'retry: 10\n: connected\n\nid: 5\nevent: record\ndata: {"seq":5,"file":"F","id":"A"}\n\n')
                h.wfile.write(b"id: 6\nevent: record\ndata: {\"seq\":6,\n")  # a torn event: never delivered
            else:
                h.wfile.write(b'id: 7\nevent: record\ndata: {"seq":7,"file":"F","id":"B"}\n\n')

        srv, c = self.serve(script)
        got = []
        for ev in c.events("main", reconnect=True, max_reconnects=1, idle_timeout=2):
            got.append((ev.id, ev.data["id"]))
        self.assertEqual(got, [("5", "A"), ("7", "B")])
        self.assertEqual(calls, [None, "5"])

    def test_events_error_status_raises(self):
        srv, c = self.serve(lambda h: h.reply(403, problem(403, "permission.denied", reason="role"), "application/problem+json"))
        with self.assertRaises(PermissionDenied):
            next(c.events("main"))


if __name__ == "__main__":
    unittest.main()
