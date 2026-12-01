# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

"""Unit tests: the record of the v1 API (fields by name) and its helpers (no server)."""

import unittest

from tfmd import Record, check_fields


class CheckFieldsTests(unittest.TestCase):
    def test_good(self):
        f = {"NAME": "Acme", "TAGS": ["a", "b"], "LINES": [{"PRODUCT": "pen", "QTY": "2"}, {"PRODUCT": "ink", "QTY": None}], "GONE": None}
        self.assertEqual(check_fields(f), f)
        self.assertIsNot(check_fields(f), f)  # a copy

    def test_an_empty_object_is_allowed(self):
        self.assertEqual(check_fields({}), {})

    def test_bad_shapes(self):
        with self.assertRaises(TypeError):
            check_fields([[["a"]]])  # the positional form is gone
        with self.assertRaises(TypeError):
            check_fields("abc")
        with self.assertRaises(ValueError):
            check_fields({"": "x"})
        with self.assertRaises(TypeError):
            check_fields({"N": 5})  # numbers are converted by the caller
        with self.assertRaises(TypeError):
            check_fields({"N": ["a", 5]})
        with self.assertRaises(TypeError):
            check_fields({"N": b"x"})
        with self.assertRaises(TypeError):
            check_fields({"N": [{"M": 5}]})
        with self.assertRaises(TypeError):
            check_fields({"N": True})


class RecordTests(unittest.TestCase):
    def setUp(self):
        self.rec = Record.of("R1", {"NAME": "Acme", "TAGS": ["red", "blue"], "EMPTY": "", "LINES": [{"P": "pen"}, {"P": "ink"}]}, etag='"e1"')

    def test_of_and_json_round_trip(self):
        self.assertEqual(self.rec.fields["TAGS"], ["red", "blue"])
        again = Record.from_json(self.rec.to_json())
        self.assertEqual(again, self.rec)

    def test_from_json_takes_the_whole_shape(self):
        r = Record.from_json(
            {"id": "A", "etag": '"m"', "fields": {"X": None, "TAXID": "***"}, "masked": ["TAXID"], "invalid": {"X": "11/12/26"}},
            etag='"h"',
        )
        self.assertEqual(r.etag, '"m"')  # the member wins over the header
        self.assertEqual(r.masked, ["TAXID"])
        self.assertTrue(r.is_masked("TAXID"))
        self.assertEqual(r.invalid, {"X": "11/12/26"})
        self.assertEqual(Record.from_json({"id": "A", "fields": {}}, etag='"h"').etag, '"h"')
        with self.assertRaises(ValueError):
            Record.from_json({"id": "A"})

    def test_reading(self):
        self.assertEqual(self.rec.get("NAME"), "Acme")
        self.assertEqual(self.rec.get("NOPE"), "")
        self.assertEqual(self.rec.get("NOPE", "-"), "-")
        self.assertEqual(self.rec.values("TAGS"), ["red", "blue"])
        self.assertEqual(self.rec.values("NAME"), ["Acme"])
        self.assertEqual(self.rec.values("EMPTY"), [])
        self.assertEqual(self.rec.rows("LINES"), [{"P": "pen"}, {"P": "ink"}])
        self.assertEqual(self.rec.rows("NAME"), [])
        self.assertIn("NAME", self.rec)
        self.assertEqual(len(self.rec), 4)

    def test_set_and_append(self):
        self.rec.set("NAME", "New").set("TAGS", ["x"])
        self.assertEqual(self.rec.get("NAME"), "New")
        self.rec.append("TAGS", "y")
        self.assertEqual(self.rec.values("TAGS"), ["x", "y"])
        self.rec.append("EMPTY", "first")
        self.assertEqual(self.rec.get("EMPTY"), ["first"])
        self.rec.append("NAME", "more")
        self.assertEqual(self.rec.get("NAME"), ["New", "more"])
        with self.assertRaises(TypeError):
            self.rec.set("NAME", 5)  # type: ignore[arg-type]

    def test_chaining_and_copy_is_deep(self):
        c = self.rec.copy()
        c.set("NAME", "changed").append("TAGS", "z")
        self.assertEqual(self.rec.get("NAME"), "Acme")
        self.assertEqual(self.rec.values("TAGS"), ["red", "blue"])
        self.assertEqual(c.values("TAGS"), ["red", "blue", "z"])
        self.assertEqual(c.etag, self.rec.etag)

    def test_the_raw_view_has_no_names(self):
        raw = Record("R", [[["a"]], [["b"]]], '"e"')
        with self.assertRaises(TypeError):
            raw.get("NAME")


if __name__ == "__main__":
    unittest.main()
