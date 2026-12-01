#!/usr/bin/env python3
# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
#
# check-crates.py - the licence gate for vendored Rust crates (the npm side is resolve.py): every crate in thirdparty/cargo-vendor
# must declare a licence expression whose every alternative chain contains an allowed licence (an OR is satisfied by one allowed
# term; an AND needs all its terms allowed). Prints one line per crate and exits 1 if any is refused, 2 if the folder is empty.
#   python3 -I check-crates.py [vendor dir]
import os, re, sys

D = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "cargo-vendor")
ALLOWED = {"MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "Unlicense", "BSL-1.0", "Unicode-3.0",
           "Unicode-DFS-2016", "0BSD", "CC0-1.0", "MPL-2.0-NO", "Apache-2.0 WITH LLVM-exception"}


def ok(expr):
    expr = expr.replace("/", " OR ").strip()
    expr = re.sub(r"\s+", " ", expr)
    # strip outer parentheses groups by evaluating AND of OR-groups
    def ev(e):
        e = e.strip()
        while e.startswith("(") and e.endswith(")") and depth_ok(e[1:-1]):
            e = e[1:-1].strip()
        parts = split_top(e, " OR ")
        if len(parts) > 1:
            return any(ev(p) for p in parts)
        parts = split_top(e, " AND ")
        if len(parts) > 1:
            return all(ev(p) for p in parts)
        return e in ALLOWED

    def depth_ok(s):
        d = 0
        for c in s:
            d += c == "("
            d -= c == ")"
            if d < 0:
                return False
        return d == 0

    def split_top(s, sep):
        out, d, cur, i = [], 0, "", 0
        while i < len(s):
            if s[i] == "(":
                d += 1
            elif s[i] == ")":
                d -= 1
            if d == 0 and s.startswith(sep, i):
                out.append(cur); cur = ""; i += len(sep); continue
            cur += s[i]; i += 1
        out.append(cur)
        return out
    return ev(expr)


names = sorted(n for n in os.listdir(D) if os.path.isdir(os.path.join(D, n))) if os.path.isdir(D) else []
if not names:
    print("REFUSED: no vendored crates found"); sys.exit(2)
bad = 0
for n in names:
    t = open(os.path.join(D, n, "Cargo.toml"), encoding="utf-8", errors="replace").read()
    m = re.search(r'^license\s*=\s*"([^"]+)"', t, re.M)
    lic = m.group(1) if m else ""
    good = bool(lic) and ok(lic)
    bad += 0 if good else 1
    print(f"{'ok     ' if good else 'REFUSED'} {n:32} {lic or '(no licence field)'}")
print(f"{len(names)} crates, {bad} refused")
sys.exit(1 if bad else 0)
