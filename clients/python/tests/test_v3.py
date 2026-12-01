# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

"""The client against a real server, interface step V3: the doorway, whoami, batch, the reads, the change feed, operations,
Idempotency-Key and streamed exports."""

from __future__ import annotations

import itertools
import unittest

from tests import _server
from tfmd import (
    ChangesGap,
    Client,
    Conflict,
    Delete,
    IdempotencyMismatch,
    NotAcceptable,
    OperationFinished,
    Patch,
    PermissionDenied,
    Put,
    RecordExists,
)

DB = "main"
_counter = itertools.count(1)
PROGRAM = "subroutine v3_price(a as number, b as number, total as number out) api\ntotal = a + b\nreturn\nend\n"


@unittest.skipUnless(_server.binary(), "no tfmd binary (build it or set TFMD_BIN)")
class V3Tests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = _server.ScratchServer()
        cls.addClassCleanup(cls.server.stop)
        s = cls.server
        cls.rw = Client(s.sock, token=s.tokens["rw"])
        cls.ro = Client(s.sock, token=s.tokens["ro"])
        cls.anon = Client(s.sock)

    def newfile(self) -> str:
        name = f"V{next(_counter)}"
        self.rw.create_file(DB, name)
        for f in ("A", "B"):
            self.rw.catalog_change(DB, {"op": "define_field", "file": name, "name": f, "type": "text"})
        return name

    # ---- the doorway -----------------------------------------------------------------------

    def test_the_doorway_the_version_readiness_and_whoami(self):
        self.assertTrue(self.anon.ready())
        self.assertEqual(self.anon.version()["api"], "v1")
        root = self.anon.root()
        self.assertIn("whoami", root["links"])
        w = self.rw.whoami()
        self.assertEqual((w.user, w.kind, w.db, w.role), ("dev1", "token", DB, "developer"))
        self.assertIn("deploy", w.scopes)
        self.assertTrue(w.gates["api"] and w.gates["api_enabled"])
        self.assertEqual(self.ro.whoami().scopes, ("read",))
        self.assertIsNotNone(self.rw.last_rate_limit)
        self.assertEqual(self.rw.last_rate_limit["window"], 60)
        self.assertEqual(self.anon.openapi()["info"]["license"]["name"], "CC-BY-SA-4.0")

    # ---- batch and the reads ---------------------------------------------------------------

    def test_batch_is_atomic_by_default_and_points_at_the_failing_item(self):
        f = self.newfile()
        res = self.rw.batch(DB, [Put(f, "a", {"A": "1"}), Put(f, "b", {"A": "2"})])
        self.assertEqual([r.status for r in res], [201, 201])
        etag = res[0].etag
        res = self.rw.batch(DB, [Patch(f, "a", {"B": "x"}, if_match=etag), Delete(f, "b")])
        self.assertEqual([r.status for r in res], [200, 204])
        self.assertEqual(self.rw.get_record(DB, f, "a").get("B"), "x")
        with self.assertRaises(Conflict) as cm:
            self.rw.batch(DB, [Put(f, "n", {"A": "n"}), Patch(f, "a", {"B": "y"}, if_match='"stale"')])
        self.assertEqual((cm.exception.pointer, cm.exception.index), ("/items/1", 1))
        self.assertEqual([r.id for r in self.rw.iter_records(DB, f)], ["a"])
        with self.assertRaises(RecordExists):
            self.rw.batch(DB, [Put(f, "a", {"A": "again"})])

    def test_a_batch_that_is_not_atomic_reports_each_item(self):
        f = self.newfile()
        res = self.rw.batch(DB, [Put(f, "a", {"A": "1"}), Patch(f, "nobody", {"A": "x"}), Put(f, "c", {"A": "3"})], atomic=False)
        self.assertEqual([(r.ok, r.status) for r in res], [(True, 201), (False, 404), (True, 201)])
        self.assertEqual(res[1].problem["code"], "record.not_found")

    def test_several_records_a_partial_read_where_and_the_files_description(self):
        f = self.newfile()
        self.rw.batch(DB, [Put(f, "a", {"A": "red", "B": "1"}), Put(f, "b", {"A": "blue", "B": "2"}), Put(f, "c", {"A": "red", "B": "3"})])
        found, missing = self.ro.get_records(DB, f, ["c", "a", "zzz"])
        self.assertEqual(([r.id for r in found], missing), (["c", "a"], ["zzz"]))
        whole = self.ro.get_record(DB, f, "a")
        part = self.ro.get_record(DB, f, "a", fields=["B"])
        self.assertEqual((part.etag, part.fields), (whole.etag, {"B": "1"}))
        self.assertEqual([r.id for r in self.ro.iter_records(DB, f, where='A = "red"')], ["a", "c"])
        d = self.ro.file_description(DB, f)
        self.assertEqual([x["name"] for x in d["fields"]], ["A", "B"])

    # ---- Idempotency-Key -------------------------------------------------------------------

    def test_a_retry_with_the_same_key_creates_one_record(self):
        f = self.newfile()
        a = self.rw.create_record(DB, f, {"A": "once"}, idempotency_key="k-" + f)
        b = self.rw.create_record(DB, f, {"A": "once"}, idempotency_key="k-" + f)
        self.assertEqual(a.id, b.id)
        self.assertEqual(len(list(self.rw.iter_records(DB, f))), 1)
        with self.assertRaises(IdempotencyMismatch):
            self.rw.create_record(DB, f, {"A": "other"}, idempotency_key="k-" + f)

    # ---- the change feed -------------------------------------------------------------------

    def test_the_change_feed_pages_and_follows(self):
        f = self.newfile()
        start = self.rw.changes_head(DB)
        self.rw.batch(DB, [Put(f, "a", {"A": "1"}), Put(f, "b", {"A": "2"}), Put(f, "c", {"A": "3"})])
        got = list(self.rw.iter_changes(DB, since=start, page_size=2))  # two pages, by cursor
        self.assertEqual([(c.file, c.id, c.action) for c in got], [(f, "a", "write"), (f, "b", "write"), (f, "c", "write")])
        self.assertTrue(got[0].seq < got[1].seq and got[0].etag)
        first = self.rw.changes(DB, since=start, page_size=2, file=f)
        self.assertIsNotNone(first.next)
        self.assertIsNone(self.rw.changes(DB, since=got[-1].seq).next)
        self.assertEqual(list(self.rw.iter_changes(DB, since=self.rw.changes_head(DB))), [])
        events = self.rw.follow_changes(DB, since=start, idle_timeout=1.5)
        ids = [e.data["id"] for e in events if e.event == "record" and e.data["file"] == f]
        self.assertEqual(ids, ["a", "b", "c"])

    def test_a_since_older_than_the_feed_keeps_is_a_gap(self):
        # an administrator makes the feed keep only the newest ten changes (a setting of the database)
        self.server._tfmd("settings", "set", "changes_keep", "10", "--db", DB)
        f = self.newfile()
        self.rw.batch(DB, [Put(f, f"r{i}", {"A": "v"}) for i in range(15)])
        with self.assertRaises(ChangesGap):
            self.rw.changes(DB, since=0)
        self.assertEqual(self.rw.changes(DB, since=self.rw.changes_head(DB)).changes, [])

    # ---- operations ------------------------------------------------------------------------

    def test_a_deploy_asked_for_as_an_operation(self):
        op = self.rw.start_operation("POST", f"/dbs/{DB}/deployments", json_body={"programs": {"v3_price": PROGRAM}, "files": {}})
        self.assertEqual(op.kind, "deploy")
        done = self.rw.wait_operation(DB, op.id, timeout=30)
        self.assertEqual(done.state, "succeeded", done)
        self.assertEqual(done.result["state"], "candidate")
        with self.assertRaises(OperationFinished):
            self.rw.cancel_operation(DB, op.id)
        with self.assertRaises(PermissionDenied):
            # a read token is refused at once, not as an operation
            self.ro.start_operation("POST", f"/dbs/{DB}/deployments", json_body={"programs": {}, "files": {}})

    # ---- exports ---------------------------------------------------------------------------

    def test_an_export_streams_every_record_and_checks_the_closing_line(self):
        f = self.newfile()
        self.rw.batch(DB, [Put(f, "a", {"A": "1", "B": "x, y"}), Put(f, "b", {"A": "2"})])
        recs = list(self.ro.export_records(DB, f))
        self.assertEqual([r["id"] for r in recs], ["a", "b"])
        rows = list(self.ro.export_records(DB, f, format="csv", fields=["B"]))
        self.assertEqual(rows[0], ["id", "B"])
        self.assertEqual(rows[1], ["a", "x, y"])
        only = list(self.ro.export_records(DB, f, where='A = "2"'))
        self.assertEqual([r["id"] for r in only], ["b"])


if __name__ == "__main__":
    unittest.main()
