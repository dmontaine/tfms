#!/usr/bin/env python3
# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
#
# check_cases_db.py - check the results of the database cases (cases-db.md, run as the module
# modules/conv-db with label db) against their stated expectations, exactly.
#   python3 -I check_cases_db.py <module-dir> <label>
import os
import sys

mod, label = sys.argv[1:3]
res = os.path.join(mod, "results", label)
exp = os.path.join(mod, "oracle", "expected")
OUT = "/tmp/claude-1000/sdx/out"
CASES = "/tmp/claude-1000/sdx/cases"
fails = []


def rd(path):
    with open(path, "rb") as fh:
        return fh.read()


def run(case, n):
    base = os.path.join(res, case, "run%d" % n)
    return rd(base + ".stdout"), rd(base + ".stderr"), int(rd(base + ".status"))


def expect(case, what, ok):
    if not ok:
        fails.append("%s: %s" % (case, what))


def want(name):
    return rd(os.path.join(exp, name))


def tree(case):
    return os.path.join(res, case, "tree")


def manifest(case):
    return rd(os.path.join(res, case, "tree.txt")).decode()


def check(case, n, out=None, err=None, status=0, err_prefix=None):
    so, se, st = run(case, n)
    expect(case, "run %d status %d, want %d" % (n, st, status), st == status)
    if out is not None:
        expect(case, "run %d stdout %r, want %r" % (n, so, out), so == out)
    if err is not None:
        expect(case, "run %d stderr %r, want %r" % (n, se, err), se == err)
    if err_prefix is not None:
        expect(case, "run %d stderr %r, want start %r and one line" % (n, se, err_prefix),
               se.startswith(err_prefix) and se.count(b"\n") == 1 and se.endswith(b"\n"))
    return so, se


def row(name, written, nxt, flags, trig=""):
    return ('{"id":"%s","fields":[[["16"]],[["%s"]],[["%s"]],[["%s"]],[["%s"]]]}\n' % (name, written, nxt, flags, trig)).encode()


cu = (b"usage: tfmd conv [--from utf8|latin1] [--key-file FILE] <source> <target>\n"  # (ruling E4b: the second line)
      b"       tfmd conv [--from utf8|latin1] [--key-file FILE] [--data-dir DIR] <source> --into <database> [--file NAME] [--dict <dictionary>]\n")
du = (b"usage: tfmd dump [--key-file FILE] [--file NAME] <database>\n"
      b"       tfmd dump --catalog [--key-file FILE] <database>\n"
      b"       tfmd dump --sd [--from utf8|latin1] <file>\n")

check("D01", 1, b"read 13, written 13, skipped 0\n", b"")
check("D01", 2, row("plain", 13, 0, 16), b"")
check("D02", 1, b"read 520, written 520, skipped 0\n", b"")
check("D02", 2, row("grow", 520, 0, 16), b"")
check("D03", 1, b"read 520, written 520, skipped 0\n", b"")
check("D03", 2, row("s", 520, 0, 24), b"")
check("D04", 1, b"read 13, written 13, skipped 0\n", b"")
check("D04", 2, row("s", 13, 42, 16), b"")
check("D05", 1, b"trigger t_audit kept: it runs once a program of that name exists in tfmd\n"
      b"read 13, written 13, skipped 0\n", b"")
check("D05", 2, row("s", 13, 0, 16, "t_audit"), b"")
err4 = (b"skipped caf\\xe9-id: the id is not valid UTF-8 (byte 4)\n"
        b"skipped l1: the record is not valid UTF-8 (byte 4)\n"
        b"skipped l2: the record is not valid UTF-8 (byte 1)\n")
check("D06", 1, b"read 5, written 2, skipped 3\n", err4, status=1)
check("D06", 2, row("latin1", 2, 0, 16), b"")
# D07
check("D07", 1, b"read 13, written 13, skipped 0\n", b"")
m = manifest("D07")
for ext in (".tfmd", ".key", ".audit", ".wal-archive"):
    expect("D07", "t%s not a 0o600 file" % ext, any(l.startswith("f 0o600 ") and l.endswith(" t" + ext) for l in m.split("\n")))
expect("D07", "a directory t", "d 0o" not in "".join(l for l in m.split("\n") if l.endswith(" t")))
# D08
check("D08", 1, b"read 520, written 520, skipped 0\n", b"")
check("D08", 2, b"read 520, written 520, skipped 0\n", b"")
so3, _ = check("D08", 3, want("grow.jsonl"), b"")
so4, _ = check("D08", 4, want("grow.jsonl"), b"")
expect("D08", "dumps differ", so3 == so4)
expect("D08", "keys equal", rd(os.path.join(tree("D08"), "a.key")) != rd(os.path.join(tree("D08"), "b.key")))
for ext in (".tfmd", ".key", ".audit", ".wal-archive"):
    for b in "ab":
        expect("D08", b + ext, os.path.isfile(os.path.join(tree("D08"), b + ext)))
# D09-D15
check("D09", 1, b"read 13, written 13, skipped 0\n", b"")
check("D09", 2, b"", err_prefix=("%s/t.tfmd is damaged: " % OUT).encode(), status=2)
check("D10", 2, b"", ("%s/t.tfmd cannot be opened: the key is wrong or the file is damaged\n" % OUT).encode(), 2)
check("D11", 2, b"", ("%s/t.tfmd cannot be opened: the master key does not open the key file\n" % OUT).encode(), 2)
nk = ("cannot read master key file %s/nokey: No such file or directory\n" % OUT).encode()
check("D12", 2, b"", nk, 2)
check("D12", 3, b"", nk, 2)
expect("D12", "u.* made", not [x for x in os.listdir(tree("D12")) if x.startswith("u.")])
check("D13", 2, b"", ("cannot open %s/t.key: No such file or directory\n" % OUT).encode(), 2)
cut = ("%s/t.tfmd is damaged: the transaction archive ends at frame 0 but the audit journal anchored frame 1\n" % OUT).encode()
check("D14", 2, b"", cut, 2)
check("D15", 2, b"", cut, 2)
expect("D15", "torn bytes kept", os.path.isfile(os.path.join(tree("D15"), "t.wal-archive.torn")))
# D16
check("D16", 2, want("plain.jsonl"), b"")
check("D16", 3, b"", ("%s/t holds no file named nosuch\n" % OUT).encode(), 2)
check("D16", 4, want("plain.jsonl"), b"")
# D17
for n, u in enumerate((du, du, du, du), 1):
    check("D17", n, b"", u, 2)
# D18
check("D18", 1, b"read 13, written 13, skipped 0\n", b"")
check("D18", 2, b"", ("%s/t.tfmd already exists\n" % OUT).encode(), 2)
expect("D18", "nothing new", not [x for x in os.listdir(tree("D18")) if x.startswith("t.tfmd.")])
# D19
check("D19", 1, b"", ("cannot read master key file %s/open: its mode is 644: only its owner may have access to a key file\n" % OUT).encode(), 2)
expect("D19", "t.* made", not [x for x in os.listdir(tree("D19")) if x.startswith("t.")])
# D20
check("D20", 1, b"read 13, written 13, skipped 0\n", (
    "made master key file %s/t.master (a development convenience: it opens every database made with it, "
    "so keep it safe)\n" % OUT).encode())
check("D20", 2, want("plain.jsonl"), b"")
expect("D20", "t.master mode", any(l.startswith("f 0o600 ") and l.endswith(" t.master") for l in manifest("D20").split("\n")))
mk = rd(os.path.join(tree("D20"), "t.master"))
expect("D20", "t.master content", len(mk) == 65 and mk.endswith(b"\n") and all(c in b"0123456789abcdef" for c in mk[:64]))

if fails:
    print("FAILURES:")
    for f in fails:
        print("  " + f)
    sys.exit(1)
print("all 20 database cases pass")
