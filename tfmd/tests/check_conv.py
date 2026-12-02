#!/usr/bin/env python3
# WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
#
# check_conv.py - check the results of the conv module's cases against the cases table.
#   python3 -I check_conv.py <module-dir> <label>
import os
import struct
import sys

mod, label = sys.argv[1:3]
res = os.path.join(mod, "results", label)
exp = os.path.join(mod, "oracle", "expected")
OUT = "/tmp/claude-1000/sdx/out"
CASES = "/tmp/claude-1000/sdx/cases"
fails = []


def rd(path, mode="rb"):
    with open(path, mode) as fh:
        return fh.read()


def run(case, n):
    d = os.path.join(res, case)
    base = os.path.join(d, "run%d" % n)
    return (rd(base + ".cmd").decode().strip(), rd(base + ".stdout"), rd(base + ".stderr"),
            int(rd(base + ".status")))


def expect(case, what, ok):
    if not ok:
        fails.append("%s: %s" % (case, what))


def want(name):
    return rd(os.path.join(exp, name))


def header(case, sub="t"):
    p = os.path.join(res, case, "tree", sub, "%0")
    b = rd(p)
    u16 = lambda o: struct.unpack_from("<H", b, o)[0]
    i32 = lambda o: struct.unpack_from("<i", b, o)[0]
    return dict(magic=b[0:2], g=i32(2), mod=i32(6), bigrec=i32(14), load=struct.unpack_from("<I", b, 22)[0],
                modval=i32(26), longest=struct.unpack_from("<h", b, 30)[0], free=i32(34), flags=u16(38),
                imap=i32(40), version=b[44], count=struct.unpack_from("<q", b, 440)[0], size=len(b),
                trig=b[45:54], size1=len(rd(os.path.join(res, case, "tree", sub, "%1"))), m1=rd(
                    os.path.join(res, case, "tree", sub, "%1"))[0:2])


def kcase(case, exp_file, conv_out, conv_status=0, conv_err=b"", dump_sd_from=None, vals=None, runs=3):
    _, so, se, st = run(case, 1)
    expect(case, "conv stdout %r" % so, so == conv_out)
    expect(case, "conv stderr %r" % se, se == conv_err)
    expect(case, "conv status %d" % st, st == conv_status)
    e = want(exp_file)
    _, d1, e1, s1 = run(case, 2)
    expect(case, "dump wmv output differs", d1 == e and e1 == b"" and s1 == 0)
    if runs == 3:
        _, d2, e2, s2 = run(case, 3)
        expect(case, "dump --sd output differs", d2 == e and s2 == conv_status and e2 == conv_err)
    if vals is not None:
        h = header(case)
        for k, v in vals.items():
            expect(case, "header %s = %r, want %r" % (k, h[k], v), h[k] == v)


P = b"WebMV CONV"
kcase("K01", "plain.jsonl", b"read 13, written 13, skipped 0\n",
      vals=dict(magic=b"TF", m1=b"TO", g=4096, mod=1, modval=1, load=264, count=14, longest=13, flags=0x10, imap=0,
                version=2, free=0, size=8192, size1=4096))
kcase("K02", "plainbe.jsonl", b"read 13, written 13, skipped 0\n",
      vals=dict(magic=b"TF", g=4096, mod=1, modval=1, load=264, count=14, longest=13, flags=0x10, imap=0, version=2))
expect("K02", "plainbe == plain", want("plainbe.jsonl") == want("plain.jsonl"))
kcase("K03", "latin1.jsonl", b"read 5, written 5, skipped 0\n", vals=dict(longest=8, load=108))
err4 = (b"skipped caf\\xe9-id: the id is not valid UTF-8 (byte 4)\n"
        b"skipped l1: the record is not valid UTF-8 (byte 4)\n"
        b"skipped l2: the record is not valid UTF-8 (byte 1)\n")
kcase("K04", "latin1-utf8.jsonl", b"read 5, written 2, skipped 3\n", conv_status=1, conv_err=err4)
kcase("K05", "utf8.jsonl", b"read 4, written 4, skipped 0\n", vals=dict(load=76))
kcase("K06", "grow.jsonl", b"read 520, written 520, skipped 0\n",
      vals=dict(g=1024, mod=77, modval=128, load=63828, bigrec=819, count=521, longest=63, free=0,
                size=1024 + 77 * 1024))
kcase("K07", "grow.jsonl", b"read 520, written 520, skipped 0\n",
      vals=dict(g=4096, bigrec=3276, mod=20, modval=32, load=64632), runs=2)
kcase("K08", "grow.jsonl", b"read 520, written 520, skipped 0\n",
      vals=dict(g=8192, bigrec=6553, mod=12, modval=16, load=74632), runs=2)
kcase("K09", "dict.jsonl",
      b"compiled code dropped from 2 I-type record(s): WebMV compiles them again\nread 8, written 8, skipped 0\n")
err10 = (b"skipped m\\x1a3: the id holds byte 0x1a, which WebMV uses as a mark\n"
         b"skipped m2: the record holds byte 0x1c, which WebMV uses as a mark\n"
         b"skipped m4: the record holds byte 0x1f, which WebMV uses as a mark\n")
kcase("K10", "marks.jsonl", b"read 5, written 2, skipped 3\n", conv_status=1, conv_err=err10)
kcase("K11", "utf8-latin1.jsonl", b"read 4, written 4, skipped 0\n", runs=2)
kcase("K12", "plain.jsonl",
      b"2 index subfile(s) not converted: build the indices again in WebMV\nread 13, written 13, skipped 0\n",
      vals=dict(imap=0), runs=2)
kcase("K13", "plain.jsonl",
      b"trigger t_audit kept: it runs once a program of that name exists in WebMV\nread 13, written 13, skipped 0\n",
      vals=dict(trig=b"\x01t_audit\x00"), runs=2)
kcase("K14", "grow.jsonl", b"read 520, written 520, skipped 0\n", vals=dict(mod=90, modval=128, flags=0x18), runs=2)
# K15
d = os.path.join(res, "K15")
a1, b1 = rd(os.path.join(d, "tree/a/%1")), rd(os.path.join(d, "tree/b/%1"))
a0, b0 = rd(os.path.join(d, "tree/a/%0")), rd(os.path.join(d, "tree/b/%0"))
expect("K15", "%1 identical", a1 == b1)
diff = [i for i in range(len(a0)) if a0[i] != b0[i]]
expect("K15", "primary differs only in 436-439: %r" % (diff[:6],),len(a0) == len(b0) and all(436 <= i <= 439 for i in diff))

SRC = CASES
# R01
for n in (1, 2):
    _, so, se, st = run("R01", n)
    expect("R01", "run %d" % n, so == b"" and st == 2 and se == (SRC + "/prog holds compiled programs (record addup): "
           "recompile them from their source in WebMV; nothing was converted\n").encode())
expect("R01", "no target", not os.path.exists(os.path.join(res, "R01", "tree", "t")))
# R02
for n, t in ((1, "t"), (2, "f"), (3, "l")):
    _, so, se, st = run("R02", n)
    expect("R02", "run %d %r" % (n, se), se == ("%s/%s already exists\n" % (OUT, t)).encode() and st == 2 and so == b"")
expect("R02", "t still empty", os.listdir(os.path.join(res, "R02", "tree", "t")) == [])
# R03
want3 = [("cannot open %s/nosuch/%%0: No such file or directory" % OUT, 2),
         ("cannot open %s/e/%%0: No such file or directory" % OUT, 2),
         ("%s/o is not an SD hashed file" % OUT, 2), (None, 0),
         ("%s/t4 is already a WebMV file" % OUT, 2)]
for n, (m, s) in enumerate(want3, 1):
    _, so, se, st = run("R03", n)
    expect("R03", "run %d %r %d" % (n, se, st), st == s and (m is None and se == b"" or se == (m + "\n").encode()))
tr = os.listdir(os.path.join(res, "R03", "tree"))
expect("R03", "targets %r" % tr, all(x not in tr for x in ("t1", "t2", "t3", "t5")) and "t4" in tr)
# R04
for n, name in ((1, "t"), (2, "u")):
    _, so, se, st = run("R04", n)
    src = "s" if n == 1 else "b"
    expect("R04", "run %d %r" % (n, se), st == 2 and se == ("%s/%s was left half-converted by an old converter and "
           "cannot be read\n" % (OUT, src)).encode())
# R05, R07
_, so, se, st = run("R05", 1)
expect("R05", repr(se), st == 2 and se == ("%s/s has file version 3, which WebMV cannot read\n" % OUT).encode())
_, so, se, st = run("R07", 1)
expect("R07", repr(se), st == 2 and se == ("%s/s uses hash type 1, which WebMV cannot read\n" % OUT).encode())
# R06
for n, src in ((1, "s"), (2, "m")):
    _, so, se, st = run("R06", n)
    pre = ("%s/%s is damaged, nothing was converted: " % (OUT, src)).encode()
    expect("R06", "run %d %r" % (n, se), st == 2 and se.startswith(pre) and se.endswith(b"\n") and so == b"")
_, so, se, st = run("R06", 3)
expect("R06", "dump --sd %r" % se, st == 2 and so == b"" and se.startswith(("%s/m is damaged, nothing was converted: " % OUT).encode()))
expect("R06", "no targets", not any(x in os.listdir(os.path.join(res, "R06", "tree")) for x in ("t", "u")))
# R08
_, so, se, st = run("R08", 1)
expect("R08", "conv", st == 0 and se == b"")
for n, nm in ((2, "plain"), (3, "plainbe")):
    _, so, se, st = run("R08", n)
    expect("R08", "run %d %r" % (n, se), st == 2 and so == b"" and se == (
        "%s/%s is an SD hashed file: read it with wmv dump --sd, or import it with wmv conv\n" % (CASES, nm)).encode())
_, so, se, st = run("R08", 4)
expect("R08", repr(se), st == 2 and so == b"" and se == ("%s/t was not finished (its conversion stopped part way)\n" % OUT).encode())
_, so, se, st = run("R08", 5)
expect("R08", repr(se), st == 2 and so == b"" and se == ("%s/t is already a WebMV file\n" % OUT).encode())
# R09
for n, nm in ((2, "u"), (4, "v")):
    _, so, se, st = run("R09", n)
    expect("R09", "run %d %r" % (n, se), st == 2 and so == b"" and se.startswith(("%s/%s is damaged: " % (OUT, nm)).encode()))
# R10
_, so, se, st = run("R10", 1)
expect("R10", "conv", st == 0 and se == b"")
_, so, se, st = run("R10", 2)
expect("R10", "dump", st == 0 and so == want("plain.jsonl"))
# R11, R12
_, so, se, st = run("R11", 1)
expect("R11", repr(se), st == 2 and se == ("cannot create %s/no/such/t: No such file or directory\n" % OUT).encode())
_, so, se, st = run("R12", 1)
expect("R12", repr(se), st == 2 and se == ("cannot create %s/ro/t: Permission denied\n" % OUT).encode())
# U01
cu = b"usage: wmv conv [--from utf8|latin1] [--group-size N] <source> <target>\n"
du = b"usage: wmv dump <file>\n       wmv dump --sd [--from utf8|latin1] <file>\n"
for case, runs in (("U01", [cu, cu, cu, du, du]), ("U02", [cu, cu, du, du]), ("U03", [cu, cu])):
    for n, u in enumerate(runs, 1):
        _, so, se, st = run(case, n)
        expect(case, "run %d %r" % (n, se), st == 2 and so == b"" and se == u)
_, so, se, st = run("U04", 1)
expect("U04", repr(se), st == 2 and se == b"unknown text encoding ascii: use utf8 or latin1\n")
_, so, se, st = run("U04", 2)
expect("U04", repr(se), st == 2 and se == b"unknown text encoding UTF8: use utf8 or latin1\n")
for n in (1, 2, 3):
    _, so, se, st = run("U05", n)
    expect("U05", "run %d" % n, st == 2 and se == b"group size must be a number from 1 to 8\n")
outs = [b"WebMV CONV 0.1.0   Copyright (c) Donald Montaine\n", b"WebMV DUMP 0.1.0   Copyright (c) Donald Montaine\n", cu, du]
for n, o in enumerate(outs, 1):
    _, so, se, st = run("U06", n)
    expect("U06", "run %d %r" % (n, so), st == 0 and so == o and se == b"")
_, so, se, st = run("U07", 1)
expect("U07", "conv %r" % se, st == 0)
_, so, se, st = run("U07", 2)
expect("U07", "dump", st == 0 and so == want("plain.jsonl"))

if fails:
    print("FAILURES:")
    for f in fails:
        print("  " + f)
    sys.exit(1)
print("all conv cases pass")
