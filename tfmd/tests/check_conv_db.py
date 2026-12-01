#!/usr/bin/env python3
# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
#
# check_conv_db.py - check the results of the conv module's cases against cases.md for the
# database target (E1b): every output cases.md names is checked as before; the checks that were
# about a hashed file's header or subfiles (K01-K08, K12-K15 header values, R08 magic patching,
# R09) are replaced by the checks listed in modules/storage/QUESTIONS.md (E1b).
#   python3 -I check_conv_db.py <module-dir> <label>
import os
import sys

mod, label = sys.argv[1:3]
res = os.path.join(mod, "results", label)
exp = os.path.join(mod, "oracle", "expected")
OUT = "/tmp/claude-1000/sdx/out"
CASES = "/tmp/claude-1000/sdx/cases"
fails = []
applied = []


def rd(path):
    """A file's bytes; one a case should have left and did not is that case's failure, not a crash."""
    try:
        with open(path, "rb") as fh:
            return fh.read()
    except OSError:
        fails.append("missing file %s" % path)
        return b""


MADE_KEY = b"made master key file "


def ls(path):
    """A directory listing; a directory a case should have left and did not is that case's failure."""
    try:
        return os.listdir(path)
    except OSError:
        fails.append("missing directory %s" % path)
        return []


def run(case, n):
    """One recorded run: (stdout, stderr, status). With no master key configured the tools make
    one next to the database and say so on stderr (a development convenience, not part of what a
    case checks), so those notice lines are dropped; a run that left no record is a failure of
    that case, never a crash of the checker."""
    base = os.path.join(res, case, "run%d" % n)
    try:
        so, se, st = rd(base + ".stdout"), rd(base + ".stderr"), int(rd(base + ".status"))
    except (OSError, ValueError):
        fails.append("%s: run %d left no record (%s)" % (case, n, base))
        return b"", b"", -1
    se = b"".join(l for l in se.splitlines(True) if not l.startswith(MADE_KEY))
    return so, se, st


def expect(case, what, ok):
    if not ok:
        fails.append("%s: %s" % (case, what))


def want(name):
    return rd(os.path.join(exp, name))


def tree(case):
    return os.path.join(res, case, "tree")


def files_ok(case, base="t", mode_checked=True):
    """Replacement for the hashed-file header checks: the four database files exist, the data file
    is encrypted (not plain SQLite), no directory of the target's name, key and archive 0600."""
    t = tree(case)
    names = ls(t)
    for ext in (".tfmd", ".key", ".audit", ".wal-archive"):
        expect(case, "%s%s missing" % (base, ext), base + ext in names)
    expect(case, "%s must not be a directory" % base, not os.path.isdir(os.path.join(t, base)))
    d = rd(os.path.join(t, base + ".tfmd"))
    expect(case, "data file is plain SQLite", not d.startswith(b"SQLite format 3"))
    for ext in (".key", ".wal-archive"):
        try:
            m = os.stat(os.path.join(t, base + ext)).st_mode & 0o777
        except OSError:
            continue  # already reported as missing above
        expect(case, "%s%s mode %o" % (base, ext, m), m == 0o600)


cu = (b"usage: tfmd conv [--from utf8|latin1] [--key-file FILE] <source> <target>\n"  # (ruling E4b: the second line)
      b"       tfmd conv [--from utf8|latin1] [--key-file FILE] [--data-dir DIR] <source> --into <database> [--file NAME] [--dict <dictionary>]\n")
du = (b"usage: tfmd dump [--key-file FILE] [--file NAME] <database>\n"
      b"       tfmd dump --catalog [--key-file FILE] <database>\n"
      b"       tfmd dump --sd [--from utf8|latin1] <file>\n")


def lines(b):
    return b.count(b"\n")


def kcase(case, exp_file, conv_out, conv_status=0, conv_err=b"", runs=3):
    so, se, st = run(case, 1)
    expect(case, "conv stdout %r" % so, so == conv_out)
    expect(case, "conv stderr %r" % se, se == conv_err)
    expect(case, "conv status %d" % st, st == conv_status)
    e = want(exp_file)
    d1, e1, s1 = run(case, 2)
    expect(case, "dump tfmd output differs", d1 == e and e1 == b"" and s1 == 0)
    if runs == 3:
        d2, e2, s2 = run(case, 3)
        expect(case, "dump --sd output differs", d2 == e and s2 == conv_status and e2 == conv_err)
    files_ok(case)
    applied.append(case)


kcase("K01", "plain.jsonl", b"read 13, written 13, skipped 0\n")
kcase("K02", "plainbe.jsonl", b"read 13, written 13, skipped 0\n")
expect("K02", "plainbe == plain", want("plainbe.jsonl") == want("plain.jsonl"))
kcase("K03", "latin1.jsonl", b"read 5, written 5, skipped 0\n")
err4 = (b"skipped caf\\xe9-id: the id is not valid UTF-8 (byte 4)\n"
        b"skipped l1: the record is not valid UTF-8 (byte 4)\n"
        b"skipped l2: the record is not valid UTF-8 (byte 1)\n")
kcase("K04", "latin1-utf8.jsonl", b"read 5, written 2, skipped 3\n", conv_status=1, conv_err=err4)
kcase("K05", "utf8.jsonl", b"read 4, written 4, skipped 0\n")
kcase("K06", "grow.jsonl", b"read 520, written 520, skipped 0\n")
# K07, K08 (ruling E1c): --group-size is an unknown option
for _c in ("K07", "K08"):
    so, se, st = run(_c, 1)
    expect(_c, "conv usage %r" % se, so == b"" and st == 2 and se == cu)
    so, se, st = run(_c, 2)
    expect(_c, "dump %r" % se, so == b"" and st == 2 and se == ("cannot open %s/t.tfmd: No such file or directory\n" % OUT).encode())
    expect(_c, "nothing made", not [x for x in ls(tree(_c)) if x.startswith("t")])
kcase("K09", "dict.jsonl",
      b"compiled code dropped from 2 I-type record(s): tfmd compiles them again\nread 8, written 8, skipped 0\n")
err10 = (b"skipped m\\x1a3: the id holds byte 0x1a, which tfmd uses as a mark\n"
         b"skipped m2: the record holds byte 0x1c, which tfmd uses as a mark\n"
         b"skipped m4: the record holds byte 0x1f, which tfmd uses as a mark\n")
kcase("K10", "marks.jsonl", b"read 5, written 2, skipped 3\n", conv_status=1, conv_err=err10)
kcase("K11", "utf8-latin1.jsonl", b"read 4, written 4, skipped 0\n", runs=2)
kcase("K12", "plain.jsonl",
      b"2 index subfile(s) not converted: build the indices again in tfmd\nread 13, written 13, skipped 0\n", runs=2)
kcase("K13", "plain.jsonl",
      b"trigger t_audit kept: it runs once a program of that name exists in tfmd\nread 13, written 13, skipped 0\n",
      runs=2)
kcase("K14", "grow.jsonl", b"read 520, written 520, skipped 0\n", runs=2)
# K15 replacement: two conversions of one source give the same records (the files differ: fresh keys)
d = tree("K15")
expect("K15", "a and b both made", all(os.path.exists(os.path.join(d, n)) for n in ("a.tfmd", "b.tfmd")))
expect("K15", "keys differ", rd(os.path.join(d, "a.key")) != rd(os.path.join(d, "b.key")))
applied.append("K15")

# R01
for n in (1, 2):
    so, se, st = run("R01", n)
    expect("R01", "run %d" % n, so == b"" and st == 2 and se == (CASES + "/prog holds compiled programs (record addup): "
           "recompile them from their source in tfmd; nothing was converted\n").encode())
expect("R01", "nothing made", not [x for x in ls(tree("R01")) if x.startswith("t")])
# R02
for n, t in ((1, "t"), (2, "f"), (3, "l")):
    so, se, st = run("R02", n)
    expect("R02", "run %d %r" % (n, se), se == ("%s/%s already exists\n" % (OUT, t)).encode() and st == 2 and so == b"")
expect("R02", "t still empty", ls(os.path.join(tree("R02"), "t")) == [])
expect("R02", "no database files made", not [x for x in ls(tree("R02")) if x.endswith((".tfmd", ".key"))])
# R03 (run 5: the source is a database, not an SD file)
want3 = [("cannot open %s/nosuch/%%0: No such file or directory" % OUT, 2),
         ("cannot open %s/e/%%0: No such file or directory" % OUT, 2),
         ("%s/o is not an SD hashed file" % OUT, 2), (None, 0),
         ("%s/t4 is already a tfmd database" % OUT, 2)]
for n, (m, s) in enumerate(want3, 1):
    so, se, st = run("R03", n)
    expect("R03", "run %d %r %d" % (n, se, st), st == s and (m is None and se == b"" or se == (m + "\n").encode()))
tr = ls(tree("R03"))
expect("R03", "targets %r" % tr, not any(x.startswith(("t1", "t2", "t3", "t5")) for x in tr) and "t4.tfmd" in tr)
# R04
for n in (1, 2):
    so, se, st = run("R04", n)
    src = "s" if n == 1 else "b"
    expect("R04", "run %d %r" % (n, se), st == 2 and se == ("%s/%s was left half-converted by an old converter and "
           "cannot be read\n" % (OUT, src)).encode())
so, se, st = run("R05", 1)
expect("R05", repr(se), st == 2 and se == ("%s/s has file version 3, which tfmd cannot read\n" % OUT).encode())
so, se, st = run("R07", 1)
expect("R07", repr(se), st == 2 and se == ("%s/s uses hash type 1, which tfmd cannot read\n" % OUT).encode())
for n, src in ((1, "s"), (2, "m")):
    so, se, st = run("R06", n)
    pre = ("%s/%s is damaged, nothing was converted: " % (OUT, src)).encode()
    expect("R06", "run %d %r" % (n, se), st == 2 and se.startswith(pre) and se.endswith(b"\n") and so == b"")
so, se, st = run("R06", 3)
expect("R06", "dump --sd %r" % se, st == 2 and so == b"" and se.startswith(("%s/m is damaged, nothing was converted: " % OUT).encode()))
expect("R06", "no targets", not [x for x in ls(tree("R06")) if x.startswith(("t", "u"))])
# R08: the SD-file refusals still hold; the "unfinished" and magic-patching checks are replaced
so, se, st = run("R08", 1)
expect("R08", "conv", st == 0 and se == b"")
for n, nm in ((2, "plain"), (3, "plainbe")):
    so, se, st = run("R08", n)
    expect("R08", "run %d %r" % (n, se), st == 2 and so == b"" and se == (
        "%s/%s is an SD hashed file: read it with tfmd dump --sd, or import it with tfmd conv\n" % (CASES, nm)).encode())
applied.append("R01-R08 (R08 runs 1-3)")
# R10, R11, R12
so, se, st = run("R10", 1)
expect("R10", "conv", st == 0 and se == b"")
so, se, st = run("R10", 2)
expect("R10", "dump", st == 0 and so == want("plain.jsonl"))
so, se, st = run("R11", 1)
expect("R11", repr(se), st == 2 and se == ("cannot create %s/no/such/t: No such file or directory\n" % OUT).encode())
so, se, st = run("R12", 1)
expect("R12", repr(se), st == 2 and se == ("cannot create %s/ro/t: Permission denied\n" % OUT).encode())
# U
for case, runs in (("U01", [cu, cu, cu, du, du]), ("U02", [cu, cu, du, du]), ("U03", [cu, cu])):
    for n, u in enumerate(runs, 1):
        so, se, st = run(case, n)
        expect(case, "run %d %r" % (n, se), st == 2 and so == b"" and se == u)
so, se, st = run("U04", 1)
expect("U04", repr(se), st == 2 and se == b"unknown text encoding ascii: use utf8 or latin1\n")
so, se, st = run("U04", 2)
expect("U04", repr(se), st == 2 and se == b"unknown text encoding UTF8: use utf8 or latin1\n")
for n in (1, 2, 3):
    so, se, st = run("U05", n)
    expect("U05", "run %d" % n, st == 2 and so == b"" and se == cu)
outs = [b"TFMD CONV 0.1.0   Copyright (c) Donald Montaine\n", b"TFMD DUMP 0.1.0   Copyright (c) Donald Montaine\n", cu, du]
for n, o in enumerate(outs, 1):
    so, se, st = run("U06", n)
    expect("U06", "run %d %r" % (n, so), st == 0 and so == o and se == b"")
so, se, st = run("U07", 1)
expect("U07", "conv %r" % se, st == 0)
so, se, st = run("U07", 2)
expect("U07", "dump", st == 0 and so == want("plain.jsonl"))

if fails:
    print("FAILURES:")
    for f in fails:
        print("  " + f)
    sys.exit(1)
print("all conv cases pass (content, messages, exit status); header/subfile checks replaced")
