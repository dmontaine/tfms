# WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

"""Integration tests against a real local WebMV server over its Unix socket (API v1).

A scratch server is started once (see ``_server.py``): database ``main``, a developer with a
read+create+update+delete+run+deploy token, one without run and deploy, a read-only token, and a
plain user's token - all made up for the run - and stopped, and its directory deleted, at the end.
Skipped when there is no binary.
"""

import itertools
import json
import os
import subprocess
import sys
import threading
import time
import unittest
from decimal import Decimal
from pathlib import Path

from tests import _server
from webmv import (
    ApiError,
    Client,
    Conflict,
    Delete,
    DeployRejected,
    Forbidden,
    LockTimeout,
    NotFound,
    PermissionDenied,
    PreconditionRequired,
    Put,
    QueryError,
    Record,
    RecordExists,
    StateConflict,
    Unauthorized,
    Unprocessable,
)

DB = "main"
PROGRAM = (
    "subroutine order_price(a as number, b as number, total as number out) api\n"
    "total = a + b\n"
    "return\n"
    "end\n"
)
BAD_PROGRAM = "subroutine bad(x as text) api\nfoo bar baz\nreturn\nend\n"

_counter = itertools.count(1)


def empty(**named):
    """What a record with no values shows: every described field of the test files, empty."""
    d = {"A": "", "B": "", "C": "", "L": []}
    d.update(named)
    return d


@unittest.skipUnless(_server.binary(), "no wmv binary (build it or set WMV_BIN)")
class IntegrationTests(unittest.TestCase):
    server: _server.ScratchServer
    rw: Client

    @classmethod
    def setUpClass(cls):
        cls.server = _server.ScratchServer()
        cls.addClassCleanup(cls.server.stop)
        s = cls.server
        cls.rw = Client(s.sock, token=s.tokens["rw"])
        cls.rw2 = Client(s.sock, token=s.tokens["rw2"])
        cls.ro = Client(s.sock, token=s.tokens["ro"])
        cls.usr = Client(s.sock, token=s.tokens["user"])
        cls.anon = Client(s.sock)

    def describe(self, name: str) -> None:
        """Describe the fields A, B, C (text) and L (a list of text) of a file."""
        for f, extra in (("A", {}), ("B", {}), ("C", {}), ("L", {"shape": "multi"})):
            self.rw.catalog_change(DB, {"op": "define_field", "file": name, "name": f, "type": "text", **extra})

    def newfile(self, described: bool = True) -> str:
        name = f"T{next(_counter)}"
        self.rw.create_file(DB, name)
        if described:
            self.describe(name)
        return name

    # ---- service, databases, files ---------------------------------------------------------

    def test_health_openapi_problems_and_no_token_needed(self):
        self.assertTrue(self.anon.health())
        doc = self.anon.openapi()
        self.assertTrue(doc["openapi"].startswith("3.1"))
        self.assertIn("/dbs/{db}/query", doc["paths"])
        self.assertNotIn("/db/{db}/query", doc["paths"])
        codes = {p["code"]: p for p in self.anon.problems()}
        self.assertEqual(codes["record.conflict"]["status"], 412)
        self.assertEqual(codes["permission.denied"]["status"], 403)

    def test_databases_shows_the_role(self):
        dbs = self.rw.databases()
        self.assertEqual([(d.name, d.role) for d in dbs], [("main", "developer")])
        self.assertEqual([(d.name, d.role) for d in self.usr.databases()], [("main", "user")])

    def test_session_of_a_token(self):
        s = self.rw.session()
        self.assertEqual(s["user"], "dev1")

    def test_create_and_list_files(self):
        f = self.rw.create_file(DB, "FILES1", sensitive=True)
        self.assertEqual(f.name, "FILES1")
        self.assertTrue(f.sensitive)
        self.assertIn("create", f.rights)
        self.assertIn("update", f.rights)
        self.assertLessEqual(set(f.rights), {"read", "create", "update", "delete", "run"})
        names = {x.name: x for x in self.rw.files(DB)}
        self.assertIn("FILES1", names)
        self.assertTrue(names["FILES1"].sensitive)
        with self.assertRaises(StateConflict) as cm:
            self.rw.create_file(DB, "FILES1")
        self.assertEqual(cm.exception.status, 409)
        self.assertEqual(cm.exception.code, "file.exists")

    def test_catalog_is_json(self):
        self.assertIsInstance(self.rw.catalog(DB), dict)

    # ---- errors from the server ------------------------------------------------------------

    def test_unauthorized_without_or_with_a_wrong_token(self):
        with self.assertRaises(Unauthorized) as cm:
            self.anon.databases()
        self.assertEqual(cm.exception.code, "auth.required")
        with self.assertRaises(Unauthorized) as cm:
            Client(self.server.sock, token="wmv_000000000000_notatoken").databases()
        self.assertEqual(cm.exception.code, "auth.token_invalid")

    def test_every_error_carries_the_request_id(self):
        with self.assertRaises(NotFound) as cm:
            self.rw.files("nodb")
        e = cm.exception
        self.assertTrue(e.request_id and e.request_id.startswith("req_"), e.request_id)
        self.assertEqual(e.request_id, e.problem.get("instance"))
        self.assertEqual(e.request_id, self.rw.last_request_id)

    def test_not_found_errors(self):
        f = self.newfile()
        with self.assertRaises(NotFound) as cm:
            self.rw.get_record(DB, f, "NOPE")
        self.assertEqual(cm.exception.code, "record.not_found")
        with self.assertRaises(NotFound) as cm:
            self.rw.get_record(DB, "NOFILE", "X")
        self.assertEqual(cm.exception.code, "file.not_found")
        with self.assertRaises(NotFound) as cm:
            self.rw.files("nodb")
        self.assertEqual(cm.exception.code, "db.not_found")

    def test_read_scoped_token_is_refused_every_write_with_scope_denied(self):
        f = self.newfile()
        self.rw.put_record(DB, f, "R1", {"A": "x"}, create_only=True)
        rec = self.ro.get_record(DB, f, "R1")  # reading is fine
        self.assertEqual(rec.get("A"), "x")
        attempts = [
            lambda: self.ro.put_record(DB, f, "R2", {"A": "y"}, create_only=True),
            lambda: self.ro.put_record(DB, f, "R1", {"A": "y"}, if_match=rec.etag),
            lambda: self.ro.patch_record(DB, f, "R1", {"A": "y"}, if_match=rec.etag),
            lambda: self.ro.create_record(DB, f, {"A": "y"}),
            lambda: self.ro.delete_record(DB, f, "R1", if_match=rec.etag),
            lambda: self.ro.transaction(DB, [Put(f, "R3", {"A": "z"}, create_only=True)]),
            lambda: self.ro.create_file(DB, "NOPE1"),
            lambda: self.ro.deploy(DB, {"order_price": PROGRAM}),
            lambda: self.ro.call(DB, "order_price", {"a": 1, "b": 2}),
        ]
        for i, attempt in enumerate(attempts):
            with self.assertRaises(PermissionDenied, msg=f"attempt {i}") as cm:
                attempt()
            self.assertEqual(cm.exception.code, "permission.denied")
            self.assertEqual(cm.exception.reason, "scope", f"attempt {i}")
            self.assertIsInstance(cm.exception, Forbidden)
            self.assertEqual(cm.exception.status, 403)
        # nothing was written
        self.assertEqual([r.id for r in self.rw.iter_records(DB, f)], ["R1"])
        self.assertEqual(self.rw.get_record(DB, f, "R1").fields, empty(A="x"))

    def test_a_scope_that_is_missing_is_the_scope_alone(self):
        # rw2 has create / update / delete but neither run nor deploy
        for attempt in (lambda: self.rw2.call(DB, "order_price", {"a": 1, "b": 2}), lambda: self.rw2.deploy(DB, {"order_price": PROGRAM})):
            with self.assertRaises(PermissionDenied) as cm:
                attempt()
            self.assertEqual(cm.exception.reason, "scope")

    def test_user_role_token_is_refused_the_raw_data(self):
        f = self.newfile()
        with self.assertRaises(PermissionDenied) as cm:
            self.usr.get_record(DB, f, "X")
        self.assertIn(cm.exception.reason, ("gate", "role"))
        with self.assertRaises(PermissionDenied):
            self.usr.query(DB, f"LIST {f}")

    def test_approvals_are_not_a_tokens_to_see(self):
        with self.assertRaises(PermissionDenied) as cm:
            self.rw.approvals(DB)
        self.assertEqual(cm.exception.status, 403)
        with self.assertRaises(PermissionDenied):
            self.rw.approval(DB, "0123456789ab")

    # ---- records ---------------------------------------------------------------------------

    def test_create_read_replace_delete(self):
        f = self.newfile()
        w = self.rw.put_record(DB, f, "C1", {"A": "Zurich Bikes", "L": ["CA", "NY"], "B": "2026-01-15"}, create_only=True)
        self.assertTrue(w.created)
        self.assertEqual(w.id, "C1")
        self.assertEqual(w.record.get("A"), "Zurich Bikes")
        rec = self.rw.get_record(DB, f, "C1")
        self.assertEqual(rec.etag, w.etag)
        self.assertEqual(rec.fields, empty(A="Zurich Bikes", L=["CA", "NY"], B="2026-01-15"))
        self.assertEqual((rec.masked, rec.invalid), ([], {}))
        rec.set("A", "Zurich Bikes AG")
        w2 = self.rw.save_record(DB, f, rec)
        self.assertFalse(w2.created)
        self.assertNotEqual(w2.etag, w.etag)
        self.assertEqual(rec.etag, w2.etag)  # save_record keeps the record current
        again = self.rw.get_record(DB, f, "C1")
        self.assertEqual(again.get("A"), "Zurich Bikes AG")
        self.assertEqual(again.values("L"), ["CA", "NY"])
        self.rw.delete_record(DB, f, "C1", if_match=again.etag)
        with self.assertRaises(NotFound):
            self.rw.get_record(DB, f, "C1")

    def test_put_replaces_and_patch_changes_only_what_is_sent(self):
        f = self.newfile()
        w = self.rw.put_record(DB, f, "P1", {"A": "a", "B": "b", "L": ["x"]}, create_only=True)
        p = self.rw.patch_record(DB, f, "P1", {"B": "b2"}, if_match=w.etag)
        self.assertEqual(p.record.fields, empty(A="a", B="b2", L=["x"]))
        self.assertNotEqual(p.etag, w.etag)
        r = self.rw.put_record(DB, f, "P1", {"A": "only"}, if_match=p.etag)
        self.assertEqual(r.record.fields, empty(A="only"))  # what was not sent became empty
        self.assertEqual(self.rw.get_record(DB, f, "P1").fields, empty(A="only"))

    def test_fields_are_by_name_and_unknown_names_are_refused_with_suggestions(self):
        f = self.newfile()
        with self.assertRaises(Unprocessable) as cm:
            self.rw.put_record(DB, f, "U1", {"AA": "x"}, create_only=True)
        e = cm.exception
        self.assertEqual(e.code, "field.unknown")
        self.assertEqual(e.field, "AA")
        self.assertIn("A", e.suggestions)
        self.assertEqual(list(self.rw.iter_records(DB, f)), [])

    def test_an_undescribed_file_has_no_named_view(self):
        f = self.newfile(described=False)
        with self.assertRaises(StateConflict) as cm:
            list(self.rw.iter_records(DB, f))
        self.assertEqual(cm.exception.code, "file.undescribed")
        self.assertEqual(list(self.rw.iter_records(DB, f, raw=True)), [])

    def test_unicode_and_odd_ids_and_values(self):
        f = self.newfile()
        ids = ["A B", "x/y", "q?&=#%", "café", "a:b"]
        for i in ids:
            self.rw.put_record(DB, f, i, {"A": f"v {i} ü中"}, create_only=True)
        for i in ids:
            self.assertEqual(self.rw.get_record(DB, f, i).get("A"), f"v {i} ü中")
        self.assertEqual({r.id for r in self.rw.iter_records(DB, f)}, set(ids))

    def test_create_only_on_existing_raises_record_exists(self):
        f = self.newfile()
        self.rw.put_record(DB, f, "E1", {"A": "first"}, create_only=True)
        with self.assertRaises(RecordExists) as cm:
            self.rw.put_record(DB, f, "E1", {"A": "second"}, create_only=True)
        e = cm.exception
        self.assertEqual(e.status, 412, "a create-only write is a failed precondition")
        self.assertEqual(e.code, "record.duplicate")
        self.assertIsInstance(e, StateConflict)
        self.assertEqual(self.rw.get_record(DB, f, "E1").get("A"), "first")

    def test_etag_conflict_carries_current_record_and_etag_and_can_be_merged(self):
        f = self.newfile()
        self.rw.put_record(DB, f, "K1", {"A": "v1", "B": "keep"}, create_only=True)
        mine = self.rw.get_record(DB, f, "K1")  # I read it ...
        theirs = self.rw2.get_record(DB, f, "K1")  # ... somebody else reads and saves first
        theirs.set("B", "theirs")
        self.rw2.save_record(DB, f, theirs)
        mine.set("A", "mine")
        with self.assertRaises(Conflict) as cm:
            self.rw.save_record(DB, f, mine)
        e = cm.exception
        self.assertEqual(e.status, 412)
        self.assertEqual(e.code, "record.conflict")
        self.assertEqual(e.current.id, "K1")
        self.assertEqual(e.current.fields, empty(A="v1", B="theirs"))
        self.assertEqual(e.etag, theirs.etag)
        self.assertEqual(e.current.etag, e.etag)
        # nothing of mine was written
        self.assertEqual(self.rw.get_record(DB, f, "K1").fields, empty(A="v1", B="theirs"))
        # merge: take their field B, keep my field A, retry under THEIR etag
        mine.set("B", e.current.get("B"))
        self.rw.put_record(DB, f, "K1", mine.fields, if_match=e.etag)
        self.assertEqual(self.rw.get_record(DB, f, "K1").fields, empty(A="mine", B="theirs"))

    def test_replace_or_delete_without_a_precondition_is_refused_by_the_server(self):
        f = self.newfile()
        self.rw.put_record(DB, f, "P1", {"A": "x"}, create_only=True)
        with self.assertRaises(PreconditionRequired) as cm:
            self.rw.put_record(DB, f, "P1", {"A": "y"})
        self.assertEqual(cm.exception.status, 428)
        self.assertEqual(self.rw.get_record(DB, f, "P1").get("A"), "x")
        etag = self.rw.get_record(DB, f, "P1").etag
        with self.assertRaises(Conflict):
            self.rw.delete_record(DB, f, "P1", if_match='"0000"')
        self.rw.delete_record(DB, f, "P1", if_match=etag)

    def test_etag_may_be_given_without_its_quotes(self):
        f = self.newfile()
        w = self.rw.put_record(DB, f, "Q1", {"A": "x"}, create_only=True)
        self.rw.put_record(DB, f, "Q1", {"A": "y"}, if_match=w.etag.strip('"'))
        self.assertEqual(self.rw.get_record(DB, f, "Q1").get("A"), "y")

    def test_create_record_takes_the_next_sequential_id(self):
        f = self.newfile()
        a = self.rw.create_record(DB, f, {"A": "one"})
        b = self.rw.create_record(DB, f, {"A": "two"})
        self.assertTrue(a.created and b.created)
        self.assertNotEqual(a.id, b.id)
        self.assertEqual(self.rw.get_record(DB, f, a.id).get("A"), "one")
        self.assertEqual(self.rw.get_record(DB, f, b.id).get("A"), "two")

    def test_a_bad_shape_is_refused_by_the_client_and_nothing_is_written(self):
        f = self.newfile()
        with self.assertRaises(TypeError):
            self.rw.put_record(DB, f, "S1", [[["flat"]]], create_only=True)  # type: ignore[arg-type]
        with self.assertRaises(TypeError):
            self.rw.put_record(DB, f, "S1", {"A": 5}, create_only=True)
        self.assertEqual(list(self.rw.iter_records(DB, f)), [])

    # ---- paging ----------------------------------------------------------------------------

    def test_record_paging_by_cursor(self):
        f = self.newfile()
        ids = [f"R{n:02d}" for n in range(1, 8)]
        for n, i in enumerate(ids):
            self.rw.put_record(DB, f, i, {"A": str(n)}, create_only=True)
        p1 = self.rw.list_records(DB, f, page_size=3)
        self.assertEqual([r.id for r in p1], ids[:3])
        self.assertTrue(p1.next)
        p2 = self.rw.list_records(DB, f, page_size=3, cursor=p1.next)
        self.assertEqual([r.id for r in p2], ids[3:6])
        p3 = self.rw.list_records(DB, f, page_size=3, cursor=p2.next)
        self.assertEqual([r.id for r in p3], ids[6:])
        self.assertIsNone(p3.next)
        self.assertEqual([r.id for r in self.rw.iter_records(DB, f, page_size=2)], ids)
        # a write between pages does not repeat or lose a record (keyset paging)
        it = self.rw.iter_records(DB, f, page_size=2)
        first = [next(it), next(it)]
        self.rw.put_record(DB, f, "R00", {"A": "early"}, create_only=True)
        rest = list(it)
        self.assertEqual([r.id for r in first + rest], ids)
        self.assertEqual([r.id for r in self.rw.iter_records(DB, f, prefix="R0", page_size=4)], ["R00"] + ids)
        self.assertEqual([r.id for r in self.rw.iter_records(DB, f, prefix="R05")], ["R05"])
        self.assertEqual(list(self.rw.iter_records(DB, f, prefix="ZZ")), [])
        with self.assertRaises(ApiError) as cm:
            self.rw.list_records(DB, f, page_size=5000)  # more than 1000 is refused, not clamped
        self.assertEqual(cm.exception.status, 400)

    # ---- transactions ----------------------------------------------------------------------

    def test_transaction_commits_all(self):
        f = self.newfile()
        a = self.rw.put_record(DB, f, "A", {"A": "a1"}, create_only=True)
        self.rw.put_record(DB, f, "B", {"A": "b1"}, create_only=True)
        b = self.rw.get_record(DB, f, "B")
        res = self.rw.transaction(
            DB,
            [
                Put(f, "A", {"A": "a2"}, if_match=a.etag),
                Put(f, "C", {"A": "c1"}, create_only=True),
                Delete(f, "B", if_match=b.etag),
            ],
        )
        self.assertEqual([(r.op, r.id) for r in res], [("put", "A"), ("put", "C"), ("delete", "B")])
        self.assertTrue(res[0].etag and res[1].etag)
        self.assertEqual([r.id for r in self.rw.iter_records(DB, f)], ["A", "C"])
        self.assertEqual(self.rw.get_record(DB, f, "A").get("A"), "a2")
        self.assertEqual(self.rw.get_record(DB, f, "A").etag, res[0].etag)

    def test_transaction_is_all_or_nothing_and_names_the_failing_operation(self):
        f = self.newfile()
        a = self.rw.put_record(DB, f, "A", {"A": "a1"}, create_only=True)
        with self.assertRaises(Conflict) as cm:
            self.rw.transaction(
                DB,
                [
                    Put(f, "NEW", {"A": "n"}, create_only=True),
                    Delete(f, "A", if_match='"stale"'),
                ],
            )
        e = cm.exception
        self.assertEqual(e.index, 1)
        self.assertEqual(e.op, 1)
        self.assertEqual(e.current.id, "A")
        self.assertEqual(e.etag, a.etag)
        self.assertEqual([r.id for r in self.rw.iter_records(DB, f)], ["A"])  # NEW was not written

    # ---- locks -----------------------------------------------------------------------------

    def test_lock_unlock_and_a_second_session_times_out(self):
        f = self.newfile()
        self.rw.put_record(DB, f, "L1", {"A": "x"}, create_only=True)
        n = self.rw.lock(DB, f, "L1", mode="update")
        self.assertIsInstance(n, int)
        with self.assertRaises(LockTimeout) as cm:
            self.rw2.lock(DB, f, "L1", mode="update", wait_seconds=0.15)
        self.assertEqual(cm.exception.status, 423)
        self.rw.unlock(DB, n)
        n2 = self.rw2.lock(DB, f, "L1", mode="update", wait_seconds=0.5)
        self.rw2.unlock(DB, n2)
        with self.assertRaises(ValueError):
            self.rw.lock(DB, f, "L1", mode="exclusive")

    # ---- queries ---------------------------------------------------------------------------

    def fill(self, f, rows):
        for i, fields in rows:
            self.rw.put_record(DB, f, i, fields, create_only=True)

    def test_query_with_parameters_never_joins_strings(self):
        f = self.newfile()
        evil = 'x" OR A <> "zzz'
        or_word = "red OR blue"
        self.fill(
            f,
            [
                ("1", {"A": "alpha", "B": "10"}),
                ("2", {"A": "beta", "B": "20"}),
                ("3", {"A": evil, "B": "30"}),
                ("4", {"A": or_word, "B": "40"}),
                ("5", {"A": 'say "hi"', "B": "50"}),
            ],
        )
        sentence = f"LIST {f} B WHERE A = :s"
        # a value with quotes and OR matches only the record that holds exactly that text
        r = self.rw.query(DB, sentence, params={"s": evil})
        self.assertEqual([row[0] for row in r.rows], ["3"])
        # the same text spliced into the sentence would have matched everything else too: show what
        # a string-joined query would return, to prove the parameter did NOT behave like that
        spliced = self.rw.query(DB, f'LIST {f} B WHERE A = "{evil}"')
        self.assertGreater(len(spliced.rows), 1)
        self.assertEqual([row[0] for row in self.rw.query(DB, sentence, params={"s": or_word}).rows], ["4"])
        self.assertEqual([row[0] for row in self.rw.query(DB, sentence, params={"s": 'say "hi"'}).rows], ["5"])
        self.assertEqual(self.rw.query(DB, sentence, params={"s": "nobody"}).rows, [])
        # lists for IN, and the column names
        r = self.rw.query(DB, f"LIST {f} A WHERE A IN :names", params={"names": ["alpha", "beta"]})
        self.assertEqual(sorted(row[0] for row in r.rows), ["1", "2"])
        self.assertEqual(r.column_names[0], "ID")
        self.assertEqual(r.dicts()[0]["ID"], r.rows[0][0])

    def test_query_errors_are_query_errors_with_positions(self):
        f = self.newfile()
        with self.assertRaises(QueryError) as cm:
            self.rw.query(DB, f"LIST {f}Z")
        e = cm.exception
        self.assertEqual(e.code, "query.unknown_file")
        self.assertEqual(e.suggestions[0], f)
        self.assertEqual(e.position["offset"], 5)
        with self.assertRaises(QueryError) as cm:
            self.rw.query(DB, f"LIST {f} WHERE A = :s")
        self.assertEqual(cm.exception.code, "query.param_missing")

    def test_a_bad_parameter_type_is_refused_before_the_request(self):
        with self.assertRaises(TypeError):
            self.rw.query(DB, "LIST X WHERE A = :s", params={"s": None})

    def test_held_answer_paging_and_csv(self):
        f = self.newfile()
        self.fill(f, [(f"{n:02d}", {"A": f"name{n:02d}", "B": str(n)}) for n in range(1, 8)])
        first = self.rw.query(DB, f"LIST {f} A", page_size=3)
        self.assertEqual(first.row_count, 7)
        self.assertEqual(len(first.rows), 3)
        self.assertTrue(first.more)
        self.assertIsNotNone(first.result_id)
        self.assertTrue(first.expires_at and first.expires_at.endswith("Z"))
        pages = list(self.rw.query_pages(DB, f"LIST {f} A", page_size=3))
        self.assertEqual([len(p.rows) for p in pages], [3, 3, 1])
        self.assertEqual([row[0] for p in pages for row in p.rows], [f"{n:02d}" for n in range(1, 8)])
        p2 = self.rw.query_page(DB, first.result_id, cursor=first.next, page_size=2)
        self.assertEqual([row[0] for row in p2.rows], ["04", "05"])
        self.rw.drop_result(DB, first.result_id)
        with self.assertRaises(NotFound):
            self.rw.query_page(DB, first.result_id, cursor=first.next)
        csv = self.rw.query_csv(DB, f"LIST {f} A WHERE A = :n", params={"n": "name03"})
        self.assertEqual(csv.splitlines(), ["ID,A", "03,name03"])

    def test_numbers_come_back_as_decimal_text(self):
        r = self.rw.deploy(DB, {"order_price": PROGRAM})
        out = self.rw.call(DB, "order_price", {"a": 1, "b": Decimal("2.50")}, version=r.version).out
        self.assertEqual(Decimal(str(out["TOTAL"])), Decimal("3.5"))

    def test_explain_and_sentence_of_a_tree(self):
        f = self.newfile()
        ex = self.rw.explain(DB, f"LIST {f} WHERE A = :s", params={"s": "a"})
        self.assertIn("plan", ex)
        tree = ex["tree"]
        sentence = self.rw.sentence_of(DB, tree)
        self.assertTrue(sentence.startswith(f"LIST {f}"))
        # a tree can be sent instead of a sentence
        self.assertEqual(self.rw.query(DB, tree=tree, params={"s": "a"}).rows, [])

    def test_saved_lists(self):
        f = self.newfile()
        self.fill(f, [("1", {"A": "a"}), ("2", {"A": "b"})])
        name = f"lst{next(_counter)}"
        held = self.rw.query(DB, f"SELECT {f} WHERE A = :v TO {name}", params={"v": "a"})
        self.assertIsNotNone(held.result_id)
        kept = self.rw.save_result(DB, held.result_id, name)
        self.assertEqual((kept["file"], kept["count"]), (f, 1))
        used = self.rw.query(DB, f"COUNT {f} USING {name}")
        self.assertEqual(str(used.rows[0][0]), "1")

    # ---- subroutines and deployments -------------------------------------------------------

    def test_deploy_makes_a_candidate_and_call_runs_it_by_version(self):
        before = self.rw.deployments(DB)
        d = self.rw.deploy(DB, {"order_price": PROGRAM})
        self.assertEqual(d.state, "candidate")
        self.assertNotEqual(d.live, d.version)
        self.assertEqual(d.programs[0]["name"], "order_price")
        after = self.rw.deployments(DB)
        self.assertEqual(after["latest"], d.version)
        self.assertEqual(after["live"], before["live"])  # deploying promoted nothing
        states = {v["version"]: v["state"] for v in after["items"]}
        self.assertEqual(states[d.version], "candidate")
        self.assertIn("created_at", after["items"][0])
        one = self.rw.deployment(DB, d.version, source=True)
        self.assertIn("order_price", json.dumps(one))
        res = self.rw.call(DB, "order_price", {"a": 2, "b": 3}, version=d.version)
        self.assertEqual(Decimal(str(res.out["TOTAL"])), 5)
        self.assertEqual(res.output, "")
        self.assertIn("order_price", json.dumps(self.rw.programs(DB, version=d.version)))
        self.assertIn("order_price", self.rw.program(DB, "order_price", version=d.version)["source"])
        with self.assertRaises(PermissionDenied):  # trusts are an administrator's, in admin mode: never a token's
            self.rw.trust(DB)
        # the live deployment is untouched: with nothing promoted, the live call finds nothing
        if after["live"] is None:
            with self.assertRaises(NotFound) as cm:
                self.rw.call(DB, "order_price", {"a": 1, "b": 1})
            self.assertEqual(cm.exception.code, "call.not_found")

    def test_call_an_unknown_subroutine(self):
        with self.assertRaises(NotFound) as cm:
            self.rw.call(DB, "no.such.thing", {}, version=1)
        self.assertIsInstance(cm.exception, ApiError)

    def test_check_and_deploy_report_every_diagnostic_and_store_nothing(self):
        before = self.rw.deployments(DB)["latest"]
        chk = self.rw.check_project(DB, programs={"bad": BAD_PROGRAM})
        self.assertFalse(chk["ok"])
        self.assertGreaterEqual(chk["errors"], 1)
        self.assertEqual(chk["diagnostics"][0]["code"], "B0001")
        one = self.rw.check_file(DB, "programs/bad.bas", BAD_PROGRAM)
        self.assertFalse(one["ok"])
        self.assertTrue(self.rw.check_project(DB, programs={"order_price": PROGRAM})["ok"])
        with self.assertRaises(DeployRejected) as cm:
            self.rw.deploy(DB, {"bad": BAD_PROGRAM})
        e = cm.exception
        self.assertEqual(e.status, 422)
        self.assertEqual(e.code, "deploy.compile_errors")
        self.assertEqual(e.diagnostics[0]["code"], "B0001")
        self.assertEqual(e.diagnostics[0]["line"], 2)
        self.assertEqual(self.rw.deployments(DB)["latest"], before)

    def test_the_client_has_no_promote(self):
        self.assertFalse(hasattr(Client, "promote"))
        self.assertFalse(hasattr(Client, "promote_deployment"))

    # ---- events ----------------------------------------------------------------------------

    def test_events_stream_and_resume(self):
        f = self.newfile()
        ids = [f"EV{n}" for n in range(4)]

        def writer(names):
            time.sleep(0.6)
            for i in names:
                self.rw.put_record(DB, f, i, {"A": "e"}, create_only=True)

        t = threading.Thread(target=writer, args=(ids[:2],))
        t.start()
        got = []
        for ev in self.ro.events(DB, idle_timeout=3):
            if ev.data.get("file") == f:
                got.append(ev)
            if len(got) == 2:
                break
        t.join()
        self.assertEqual([e.data["id"] for e in got], ids[:2])
        self.assertTrue(all(e.event == "record" and e.data["action"] == "write" for e in got))
        self.assertTrue(all("at" in e.data and e.data["at"].endswith("Z") for e in got))
        self.assertEqual(got[0].data["etag"], self.rw.get_record(DB, f, ids[0]).etag)
        # more writes happen while nobody is listening ...
        for i in ids[2:]:
            self.rw.put_record(DB, f, i, {"A": "e"}, create_only=True)
        # ... and resuming after the first event yields the rest, in order, with no repeat of the first
        later = [e for e in self.ro.events(DB, last_event_id=got[0].id, idle_timeout=1.5) if e.data.get("file") == f]
        self.assertEqual([e.data["id"] for e in later], ids[1:])
        self.assertNotIn(got[0].id, [e.id for e in later])
        seqs = [e.data["seq"] for e in later]
        self.assertEqual(seqs, sorted(seqs))
        # resuming after the last one gives nothing new
        self.assertEqual([e for e in self.ro.events(DB, last_event_id=later[-1].id, idle_timeout=1) if e.data.get("file") == f], [])

    def test_events_for_a_user_token_are_refused(self):
        with self.assertRaises(PermissionDenied):
            next(self.usr.events(DB, idle_timeout=1))

    def test_the_retired_v0_prefix_answers_a_problem(self):
        c = Client(self.server.sock, token=self.server.tokens["rw"])
        c._base = "/api/" + "v" + "0"  # the retired prefix
        with self.assertRaises(NotFound) as cm:
            c._json("GET", "/databases")
        self.assertEqual(cm.exception.code, "route.retired")


@unittest.skipUnless(_server.binary(), "no wmv binary (build it or set WMV_BIN)")
class CommandLineTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = _server.ScratchServer()
        cls.addClassCleanup(cls.server.stop)
        cls.rw = Client(cls.server.sock, token=cls.server.tokens["rw"])
        cls.rw.create_file(DB, "CLI1")
        for f in ("A", "B"):
            cls.rw.catalog_change(DB, {"op": "define_field", "file": "CLI1", "name": f, "type": "text"})
        cls.root = Path(__file__).resolve().parents[1]

    def run_cli(self, *args, token="rw", stdin=None, env_extra=None):
        env = {k: v for k, v in os.environ.items() if not k.startswith(("TFMD_", "WMV_"))}
        env.update(WMV_SOCKET=self.server.sock, WMV_DB=DB, PYTHONDONTWRITEBYTECODE="1")
        if token:
            env["WMV_TOKEN"] = self.server.tokens[token]
        env.update(env_extra or {})
        return subprocess.run(
            [sys.executable, "-m", "webmv", *args],
            cwd=self.root,
            env=env,
            capture_output=True,
            text=True,
            input=stdin,
            timeout=60,
        )

    def test_put_get_patch_conflict_query_call(self):
        r = self.run_cli("put", "CLI1", "A", "--field", "A=alpha", "--field", "B=10", "--create")
        self.assertEqual(r.returncode, 0, r.stderr)
        etag = json.loads(r.stdout)["etag"]
        r = self.run_cli("get", "CLI1", "A")
        self.assertEqual(r.returncode, 0, r.stderr)
        rec = json.loads(r.stdout)
        self.assertEqual(rec["fields"], {"A": "alpha", "B": "10"})
        self.assertEqual((rec["masked"], rec["invalid"]), ([], {}))
        self.assertEqual(rec["etag"], etag)
        # replace under the ETag, with the named object on standard input
        r = self.run_cli("put", "CLI1", "A", "--fields-json", "-", "--if-match", etag, stdin='{"A": "beta", "B": "20"}')
        self.assertEqual(r.returncode, 0, r.stderr)
        etag2 = json.loads(r.stdout)["etag"]
        # patch changes only what is sent
        r = self.run_cli("patch", "CLI1", "A", "--field", "B=21", "--if-match", etag2)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.rw.get_record(DB, "CLI1", "A").fields, {"A": "beta", "B": "21"})
        # the stale ETag now fails: exit 1, the problem document on standard error
        r = self.run_cli("put", "CLI1", "A", "--field", "A=gamma", "--if-match", etag)
        self.assertEqual(r.returncode, 1)
        problem = json.loads(r.stderr.splitlines()[0])
        self.assertEqual(problem["code"], "record.conflict")
        self.assertTrue(problem["instance"].startswith("req_"))
        self.assertEqual(self.rw.get_record(DB, "CLI1", "A").fields, {"A": "beta", "B": "21"})
        # create over an existing record
        r = self.run_cli("put", "CLI1", "A", "--field", "A=x", "--create")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(json.loads(r.stderr.splitlines()[0])["code"], "record.duplicate")
        # a query whose parameter holds quotes and OR
        self.run_cli("put", "CLI1", "B", "--field", 'A=a" OR A <> "q', "--create")
        r = self.run_cli("query", "LIST CLI1 A WHERE A = :s", "--param", 's=a" OR A <> "q')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([row[0] for row in json.loads(r.stdout)["rows"]], ["B"])
        r = self.run_cli("query", "LIST CLI1 A WHERE A IN :n", "--param-json", 'n=["beta","nothing"]', "--as", "csv")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines()[0], "ID,A")
        # databases / files
        self.assertEqual(json.loads(self.run_cli("databases").stdout)[0]["name"], DB)
        self.assertIn("CLI1", [f["name"] for f in json.loads(self.run_cli("files").stdout)])

    def test_fields_json_must_be_an_object(self):
        r = self.run_cli("put", "CLI1", "Z", "--fields-json", '[[["a"]]]', "--create")
        self.assertEqual(r.returncode, 2)
        self.assertIn("object", r.stderr)

    def test_call_prints_the_out_parameters(self):
        d = self.rw.deploy(DB, {"order_price": PROGRAM})
        r = self.run_cli("call", "order_price", "--arg-json", "a=1", "--arg-json", "b=2.50", "--version", str(d.version))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(Decimal(str(json.loads(r.stdout)["out"]["TOTAL"])), Decimal("3.5"))

    def test_the_token_comes_only_from_the_environment(self):
        r = self.run_cli("databases", token=None)
        self.assertEqual(r.returncode, 2)
        self.assertIn("WMV_TOKEN", r.stderr)
        # there is no option that takes a token
        r = self.run_cli("--token", "wmv_x", "databases")
        self.assertEqual(r.returncode, 2)
        self.assertRegex(r.stderr, "unrecognized arguments|invalid choice")
        self.assertNotIn("--token", self.run_cli("--help").stdout)
        # the read token's refusal is the server's, reported as exit 1
        r = self.run_cli("put", "CLI1", "Z", "--field", "A=x", "--create", token="ro")
        self.assertEqual(r.returncode, 1)
        problem = json.loads(r.stderr.splitlines()[0])
        self.assertEqual((problem["code"], problem["reason"]), ("permission.denied", "scope"))

    def test_missing_server_and_database(self):
        r = self.run_cli("databases", env_extra={"WMV_SOCKET": ""})
        self.assertEqual(r.returncode, 2)
        self.assertIn("where the server is", r.stderr)
        r = self.run_cli("files", env_extra={"WMV_DB": ""})
        self.assertEqual(r.returncode, 2)
        self.assertIn("database", r.stderr)

    def test_an_old_variable_name_is_refused_naming_the_new_one(self):
        # RN16: TFMD_TOKEN set without WMV_TOKEN is an error, never silently ignored
        r = self.run_cli("databases", token=None, env_extra={"TFMD_TOKEN": self.server.tokens["rw"]})
        self.assertEqual(r.returncode, 2)
        self.assertIn("WMV_TOKEN", r.stderr)
        self.assertIn("TFMD_TOKEN", r.stderr)


if __name__ == "__main__":
    unittest.main()
